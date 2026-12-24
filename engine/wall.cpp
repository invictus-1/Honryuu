// Honryuu's small wall around libtorrent. See wall.h.

#include "wall.h"

#include <libtorrent/add_torrent_params.hpp>
#include <libtorrent/aux_/resolver.hpp>
#include <libtorrent/alert_types.hpp>
#include <libtorrent/announce_entry.hpp>
#include <libtorrent/create_torrent.hpp>
#include <libtorrent/file_storage.hpp>
#include <libtorrent/hex.hpp>
#include <libtorrent/peer_info.hpp>
#include <libtorrent/ip_filter.hpp>
#include <libtorrent/load_torrent.hpp>
#include <libtorrent/magnet_uri.hpp>
#include <libtorrent/read_resume_data.hpp>
#include <libtorrent/session.hpp>
#include <libtorrent/session_params.hpp>
#include <libtorrent/session_stats.hpp>
#include <libtorrent/settings_pack.hpp>
#include <libtorrent/torrent_handle.hpp>
#include <libtorrent/torrent_info.hpp>
#include <libtorrent/torrent_status.hpp>
#include <libtorrent/write_resume_data.hpp>

#include <algorithm>
#include <chrono>
#include <set>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <exception>
#include <map>
#include <sstream>
#include <string>
#include <type_traits>
#include <utility>
#include <variant>
#include <vector>

namespace lt = libtorrent;

struct hr_session {
	lt::session ses;
	// The id each torrent got when it was added, and keeps: what a magnet link
	// leads to can turn out to have a second hash, and then get_best() changes.
	// A handle stays a good key after its torrent is gone.
	std::map<lt::torrent_handle, std::string> ids;
	// Peer exchange: people a torrent's others know about. libtorrent never uses it for private torrents.
	std::set<lt::torrent_handle> magnets;
	std::map<lt::torrent_handle, std::chrono::steady_clock::time_point> pending_layers;
	bool pex = true;
	explicit hr_session(lt::session_params&& p) : ses(std::move(p)) {}
};

namespace {

void set_err(char* err, size_t errlen, std::string const& msg)
{
	if (err == nullptr || errlen == 0) return;
	std::snprintf(err, errlen, "%s", msg.c_str());
}

// Event text is one line. Replace anything that could break the line format.
std::string one_line(std::string s)
{
	for (auto& c : s)
		if (c == '\n' || c == '\r' || c == '\t') c = ' ';
	return s;
}

std::string id_of(lt::info_hash_t const& ih)
{
	std::ostringstream os;
	os << ih.get_best();
	return os.str();
}

void remember(hr_session* s, lt::torrent_handle const& h, char* id_out)
{
	std::string const id = id_of(h.info_hashes());
	s->ids[h] = id;
	std::snprintf(id_out, 65, "%s", id.c_str());
}

// libtorrent finds a torrent by each of its hashes, so also by its first id.
lt::torrent_handle find(hr_session* s, char const* id)
{
	lt::sha1_hash h;
	if (id == nullptr || std::strlen(id) != 40 || !lt::aux::from_hex({id, 40}, h.data())) return {};
	return s->ses.find_torrent(h);
}

// Neither paused nor forced: paused for now, and the queue starts it. A torrent
// added without "paused" would start at once, no matter how many others run.
lt::torrent_flags_t flags_of(unsigned f)
{
	lt::torrent_flags_t r{};
	if (f & HR_PAUSED) r |= lt::torrent_flags::paused;
	else if (!(f & HR_FORCED)) r |= lt::torrent_flags::auto_managed | lt::torrent_flags::paused;
	if (f & HR_IN_ORDER) r |= lt::torrent_flags::sequential_download;
	return r;
}

// libtorrent cleans the names in a torrent, but takes new ones as they are.
bool stays_below(std::string const& name)
{
	if (name.find_first_of(":/") != std::string::npos) return false;
	std::istringstream in(name + "\\");
	std::string part;
	while (std::getline(in, part, '\\'))
		if (part.empty() || part == "." || part == "..") return false;
	return true;
}

// qBittorrent's ending for files that aren't complete yet.
std::string const unfinished = ".!qB";

// Bigger lists of files don't fit into a message.
constexpr size_t longest_list = 30 * 1024 * 1024;

// More block hashes than this (v2 torrents) aren't kept in the resume data.
constexpr size_t most_hashes = 8 * 1024 * 1024;

constexpr lt::torrent_flags_t our_flags = lt::torrent_flags::paused
	| lt::torrent_flags::auto_managed | lt::torrent_flags::sequential_download;

// "torrent" events: everything the list shows, except the name.
std::string status_line(std::string const& id, lt::torrent_status const& st)
{
	auto const n = [](auto v) { return " " + std::to_string(v); };
	return id
		+ n(static_cast<int>(st.state)) + n(st.progress_ppm) + n(st.num_peers) + n(st.num_seeds)
		+ n(st.download_payload_rate) + n(st.upload_payload_rate)
		+ n(st.total_wanted_done) + n(st.total_wanted) + n(st.all_time_upload)
		+ " " + (st.errc ? "error" : "ok")
		+ n(static_cast<int>(st.queue_position))
		+ n(bool(st.flags & lt::torrent_flags::paused) ? 1 : 0)
		+ n(bool(st.flags & lt::torrent_flags::auto_managed) ? 1 : 0)
		+ n(bool(st.flags & lt::torrent_flags::sequential_download) ? 1 : 0)
		+ n(st.has_metadata ? 1 : 0)
		+ n(static_cast<std::int64_t>(st.finished_duration.count()))
		+ n(st.list_peers) + n(st.all_time_download)
		+ n(st.current_tracker.empty() ? 0 : 1);
}

// The server's name only: the rest of a tracker's address can hold a personal key.
std::string host_of(std::string const& url)
{
	auto a = url.find("://");
	a = a == std::string::npos ? 0 : a + 3;
	auto b = url.find_first_of("/?#", a);
	std::string h = url.substr(a, b == std::string::npos ? b : b - a);
	auto at = h.rfind('@');
	if (at != std::string::npos) h = h.substr(at + 1);
	for (auto& c : h) if (static_cast<unsigned char>(c) <= ' ') c = '_';
	return h.empty() ? "-" : h.substr(0, 200);
}

char const* sock_name(lt::socket_type_t t)
{
	switch (t) {
		case lt::socket_type_t::tcp: return "tcp";
		case lt::socket_type_t::utp: return "utp";
		case lt::socket_type_t::tcp_ssl: return "tcp_ssl";
		case lt::socket_type_t::utp_ssl: return "utp_ssl";
		case lt::socket_type_t::socks5: return "socks5";
		case lt::socket_type_t::http: return "http";
		default: return "other";
	}
}

// Parses "name=value" lines into a settings pack. Unknown names are an error,
// so a typo can never silently leave a safety setting at its default.
// "honryuu_pex" is ours, not libtorrent's: -1 in `pex` if it isn't there.
bool parse_settings(char const* text, lt::settings_pack& pack, std::string& err, int& pex)
{
	pex = -1;
	std::istringstream in(text ? text : "");
	std::string line;
	while (std::getline(in, line)) {
		if (!line.empty() && line.back() == '\r') line.pop_back();
		if (line.empty() || line[0] == '#') continue;
		auto eq = line.find('=');
		if (eq == std::string::npos) { err = "bad setting line: " + line; return false; }
		std::string name = line.substr(0, eq);
		std::string value = line.substr(eq + 1);
		if (name == "honryuu_pex") {
			if (value != "0" && value != "1") { err = "bad true/false for " + name; return false; }
			pex = value == "1";
			continue;
		}
		int const idx = lt::setting_by_name(name);
		if (idx < 0) { err = "unknown setting: " + name; return false; }
		switch (idx & lt::settings_pack::type_mask) {
			case lt::settings_pack::string_type_base:
				pack.set_str(idx, value);
				break;
			case lt::settings_pack::int_type_base:
				try { pack.set_int(idx, std::stoi(value)); }
				catch (...) { err = "bad number for " + name; return false; }
				break;
			case lt::settings_pack::bool_type_base:
				if (value == "true" || value == "1") pack.set_bool(idx, true);
				else if (value == "false" || value == "0") pack.set_bool(idx, false);
				else { err = "bad true/false for " + name; return false; }
				break;
			default:
				err = "unsupported setting: " + name;
				return false;
		}
	}
	// Whatever is asked for, "file_done" events always come too.
	if (pack.has_val(lt::settings_pack::alert_mask))
		pack.set_int(lt::settings_pack::alert_mask, pack.get_int(lt::settings_pack::alert_mask)
			| static_cast<int>(static_cast<std::uint32_t>(lt::alert_category::file_progress)));
	return true;
}

// Size limits for anything parsed from outside. Generous for real torrents.
lt::load_torrent_limits limits()
{
	lt::load_torrent_limits l;
	l.max_buffer_size = 32 * 1024 * 1024;
	l.max_pieces = 0x200000;
	l.max_decode_depth = 100;
	l.max_decode_tokens = 3000000;
	return l;
}

void emit(hr_event_fn fn, void* ctx, char const* kind, std::string const& text,
	std::vector<char> const* blob = nullptr)
{
	std::string t = one_line(text);
	fn(ctx, kind, t.c_str(),
		blob ? reinterpret_cast<uint8_t const*>(blob->data()) : nullptr,
		blob ? blob->size() : 0);
}

// What the list and the history want to know once: private or not, a link to
// find it again, and the names of its trackers.
void emit_about(lt::torrent_handle const& h, std::string const& id, hr_event_fn fn, void* ctx)
{
	auto const st = h.status(lt::torrent_handle::query_name | lt::torrent_handle::query_torrent_file);
	emit(fn, ctx, "name", id + " " + st.name.substr(0, 2000));
	auto const ti = st.torrent_file.lock();
	bool const priv = ti && ti->priv();
	// A private torrent's trackers hold a personal key, and it can't be found
	// without them: no link. Nor while nobody knows yet whether it's private.
	std::string link;
	if (ti && !priv) {
		lt::add_torrent_params p;
		p.info_hashes = h.info_hashes();
		p.name = st.name.substr(0, 300);
		for (auto const& t : h.trackers()) if (p.trackers.size() < 20) p.trackers.push_back(t.url);
		link = lt::make_magnet_uri(p);
	}
	if (link.size() > 8000) link = link.substr(0, link.find('&'));
	std::string out = (priv ? "1\n" : "0\n") + one_line(link) + "\n";
	std::vector<std::string> hosts;
	for (auto const& t : h.trackers()) {
		std::string const host = host_of(t.url);
		if (std::find(hosts.begin(), hosts.end(), host) != hosts.end()) continue;
		hosts.push_back(host);
		out += host + "\n";
		if (hosts.size() == 50) break;
	}
	std::vector<char> const blob(out.begin(), out.end());
	emit(fn, ctx, "about", id, &blob);
}

void handle_alert(hr_session* s, lt::alert* a, hr_event_fn fn, void* ctx)
{
	// Throws for a torrent that was removed: nobody wants to hear of it any more.
	auto const id = [s](lt::torrent_handle const& h) -> std::string const& { return s->ids.at(h); };
	if (auto* la = lt::alert_cast<lt::listen_succeeded_alert>(a)) {
		emit(fn, ctx, "listen_ok", std::string(sock_name(la->socket_type)) + " "
			+ la->address.to_string() + " " + std::to_string(la->port));
	}
	else if (auto* lf = lt::alert_cast<lt::listen_failed_alert>(a)) {
		emit(fn, ctx, "listen_fail", std::string(sock_name(lf->socket_type)) + " "
			+ std::to_string(lf->port) + " " + lf->error.message());
	}
	else if (auto* ic = lt::alert_cast<lt::incoming_connection_alert>(a)) {
		emit(fn, ctx, "incoming", sock_name(ic->socket_type));
	}
	else if (auto* pd = lt::alert_cast<lt::peer_disconnected_alert>(a)) {
		// The reason only, never who it was.
		emit(fn, ctx, "peer_end", std::string(lt::operation_name(pd->op)) + ": " + pd->error.message());
	}
	else if (auto* pb = lt::alert_cast<lt::peer_blocked_alert>(a)) {
		// Why, and what kind of address. Never the address itself.
		lt::address addr;
		if (auto const* ep = std::get_if<0>(&pb->ep))
			addr = static_cast<lt::tcp::endpoint const&>(*ep).address();
		std::string kind = "public";
		if (addr.is_v4()) {
			auto const b = addr.to_v4().to_bytes();
			if (b[0] == 10 || b[0] == 127 || (b[0] == 192 && b[1] == 168)
				|| (b[0] == 172 && b[1] >= 16 && b[1] < 32)
				|| (b[0] == 100 && b[1] >= 64 && b[1] < 128))
				kind = "private";
		}
		emit(fn, ctx, "peer_end", "blocked: reason " + std::to_string(pb->reason) + ", " + kind + " address");
	}
	else if (auto* sr = lt::alert_cast<lt::save_resume_data_alert>(a)) {
		// Up to 64 bytes for every 16 KiB of the files: hundreds of MB for a big
		// torrent. Without them it goes on with the hashes in the .torrent.
		auto& trees = sr->params.merkle_trees;
		size_t hashes = 0;
		for (auto const& t : trees) hashes += t.size() * 32;
		std::remove_reference_t<decltype(trees)> aside;
		if (hashes > most_hashes) std::swap(aside, trees);
		std::vector<char> const buf = lt::write_resume_data_buf(sr->params);
		// The .torrent below needs them again.
		if (hashes > most_hashes) std::swap(aside, trees);
		emit(fn, ctx, "resume", id(sr->handle), &buf);
		if (sr->params.ti) {
			// Only there when asked for: a magnet link turns into a .torrent.
			try {
				bool const strict = s->magnets.count(sr->handle) != 0
					&& sr->params.ti->v2() && !sr->params.ti->v1();
				auto const later = [&] {
					s->pending_layers[sr->handle] = std::chrono::steady_clock::now() + std::chrono::seconds(15);
				};
				std::vector<char> t;
				try {
					t = lt::write_torrent_file_buf(sr->params,
						strict ? lt::write_torrent_flags_t{} : lt::write_flags::allow_missing_piece_layer);
				}
				catch (lt::system_error const& e) {
					if (!strict || (e.code() != lt::errors::torrent_missing_piece_layer
						&& e.code() != lt::errors::torrent_invalid_piece_layer)) throw;
					later();
					return;
				}
				// Even a full-length sparse layer can still contain holes. Check
				// the roots with the same reader that will reopen it on restart.
				if (strict) {
					lt::error_code ec;
					auto parsed = lt::load_torrent_buffer(
						{t.data(), static_cast<std::ptrdiff_t>(t.size())}, ec, limits());
					if (ec == lt::errors::torrent_missing_piece_layer || ec == lt::errors::torrent_invalid_piece_layer) {
						later();
						return;
					}
					if (ec || !parsed.ti || parsed.ti->info_hashes() != sr->params.ti->info_hashes()) {
						emit(fn, ctx, "resume_fail", id(sr->handle) + " invalid metadata");
						return;
					}
				}
				s->pending_layers.erase(sr->handle);
				emit(fn, ctx, "torrent_file", id(sr->handle), &t);
			}
			catch (std::exception const& ex) { emit(fn, ctx, "resume_fail", id(sr->handle) + " " + ex.what()); }
		}
	}
	else if (auto* sf = lt::alert_cast<lt::save_resume_data_failed_alert>(a)) {
		if (sf->error != lt::errors::resume_data_not_modified)
			emit(fn, ctx, "resume_fail", id(sf->handle) + " " + sf->error.message());
	}
	else if (auto* tf = lt::alert_cast<lt::torrent_finished_alert>(a)) {
		emit(fn, ctx, "finished", id(tf->handle));
	}
	else if (auto* fc = lt::alert_cast<lt::file_completed_alert>(a)) {
		emit(fn, ctx, "file_done", id(fc->handle) + " " + std::to_string(static_cast<int>(fc->index)));
	}
	else if (auto* te = lt::alert_cast<lt::torrent_error_alert>(a)) {
		emit(fn, ctx, "torrent_error", id(te->handle) + " " + te->error.message());
	}
	else if (auto* fe = lt::alert_cast<lt::file_error_alert>(a)) {
		emit(fn, ctx, "file_error", id(fe->handle) + " " + fe->error.message());
	}
	else if (auto* su = lt::alert_cast<lt::state_update_alert>(a)) {
		for (auto const& st : su->status) {
			auto const known = s->ids.find(st.handle);
			if (known != s->ids.end()) emit(fn, ctx, "torrent", status_line(known->second, st));
		}
	}
	else if (auto* md = lt::alert_cast<lt::metadata_received_alert>(a)) {
		emit(fn, ctx, "metadata", id(md->handle));
		emit_about(md->handle, id(md->handle), fn, ctx);
	}
	else if (auto* rm = lt::alert_cast<lt::torrent_removed_alert>(a)) {
		emit(fn, ctx, "removed", id(rm->handle));
		s->pending_layers.erase(rm->handle);
		s->magnets.erase(rm->handle);
		s->ids.erase(rm->handle);
	}
	else if (auto* tr = lt::alert_cast<lt::tracker_reply_alert>(a)) {
		emit(fn, ctx, "tracker_reply", id(tr->handle) + " " + std::to_string(tr->num_peers));
	}
	else if (auto* tq = lt::alert_cast<lt::tracker_error_alert>(a)) {
		emit(fn, ctx, "tracker_error", id(tq->handle) + " " + tq->error.message());
	}
	else if (auto* dr = lt::alert_cast<lt::dht_reply_alert>(a)) {
		emit(fn, ctx, "dht_reply", id(dr->handle) + " " + std::to_string(dr->num_peers));
	}
	else if (lt::alert_cast<lt::dht_bootstrap_alert>(a)) {
		emit(fn, ctx, "dht_bootstrap", "");
	}
	else if (auto* ds = lt::alert_cast<lt::dht_stats_alert>(a)) {
		int nodes = 0;
		for (auto const& b : ds->routing_table) nodes += b.num_nodes;
		emit(fn, ctx, "dht_nodes", std::to_string(nodes));
	}
	else if (auto* ta = lt::alert_cast<lt::add_torrent_alert>(a)) {
		if (ta->error) emit(fn, ctx, "add_error", ta->error.message());
		else emit_about(ta->handle, id(ta->handle), fn, ctx);
	}
	else if (auto* ss = lt::alert_cast<lt::session_stats_alert>(a)) {
		// Everything since this worker started, in and out: all connections,
		// the uTP ones of them, DHT, trackers, files only.
		static int const want[] = {
			lt::find_metric_idx("net.recv_bytes"), lt::find_metric_idx("net.sent_bytes"),
			lt::find_metric_idx("net.recv_utp_bytes"), lt::find_metric_idx("net.sent_utp_bytes"),
			lt::find_metric_idx("dht.dht_bytes_in"), lt::find_metric_idx("dht.dht_bytes_out"),
			lt::find_metric_idx("net.recv_tracker_bytes"), lt::find_metric_idx("net.sent_tracker_bytes"),
			lt::find_metric_idx("net.recv_payload_bytes"), lt::find_metric_idx("net.sent_payload_bytes")};
		auto const c = ss->counters();
		std::string t;
		for (int const i : want) {
			if (!t.empty()) t += ' ';
			t += std::to_string(i < 0 || i >= static_cast<int>(c.size()) ? 0 : c[i]);
		}
		emit(fn, ctx, "traffic", t);
	}
}

} // namespace

extern "C" {

hr_session* hr_session_new(const char* settings, char* err, size_t errlen)
{
	try {
		lt::settings_pack pack;
		std::string e;
		int pex;
		if (!parse_settings(settings, pack, e, pex)) { set_err(err, errlen, e); return nullptr; }
		lt::session_params params(std::move(pack));
		auto* s = new hr_session(std::move(params));
		if (pex >= 0) s->pex = pex == 1;
		return s;
	}
	catch (std::exception const& ex) { set_err(err, errlen, ex.what()); }
	catch (...) { set_err(err, errlen, "unknown error"); }
	return nullptr;
}

int hr_apply_settings(hr_session* s, const char* settings, char* err, size_t errlen)
{
	try {
		lt::settings_pack pack;
		std::string e;
		int pex;
		if (!parse_settings(settings, pack, e, pex)) { set_err(err, errlen, e); return -1; }
		s->ses.apply_settings(std::move(pack));
		if (pex >= 0 && s->pex != (pex == 1)) {
			s->pex = pex == 1;
			for (auto const& h : s->ses.get_torrents()) {
				if (s->pex) h.unset_flags(lt::torrent_flags::disable_pex);
				else h.set_flags(lt::torrent_flags::disable_pex);
			}
		}
		return 0;
	}
	catch (std::exception const& ex) { set_err(err, errlen, ex.what()); }
	catch (...) { set_err(err, errlen, "unknown error"); }
	return -1;
}

int hr_add_torrent(hr_session* s, const uint8_t* torrent, size_t len,
	const uint8_t* resume, size_t resume_len, const char* save_path,
	unsigned flags, const uint8_t* prio, size_t prio_len,
	const char* names, char* id_out, char* err, size_t errlen)
{
	try {
		lt::error_code ec;
		lt::add_torrent_params t = lt::load_torrent_buffer(
			{reinterpret_cast<char const*>(torrent), static_cast<std::ptrdiff_t>(len)}, ec, limits());
		if (ec || !t.ti) { set_err(err, errlen, "bad torrent: " + ec.message()); return -1; }

		lt::add_torrent_params p = t;
		if (resume != nullptr && resume_len > 0) {
			lt::error_code rec;
			lt::add_torrent_params r = lt::read_resume_data(
				{reinterpret_cast<char const*>(resume), static_cast<std::ptrdiff_t>(resume_len)}, rec, limits());
			// An older libtorrent only knew one of the two ids a torrent can have.
			lt::info_hash_t const has = r.info_hashes, want = t.ti->info_hashes();
			if (!rec && (has.has_v1() || has.has_v2()) && (!has.has_v1() || has.v1 == want.v1)
				&& (!has.has_v2() || has.v2 == want.v2)) {
				if (r.merkle_trees.empty()) {
					r.merkle_trees = t.merkle_trees;
					r.merkle_tree_mask = t.merkle_tree_mask;
					r.verified_leaf_hashes = t.verified_leaf_hashes;
				}
				r.info_hashes = want;
				// Keep only the progress from the resume data. Where files go,
				// which torrent it is, and whom to contact always come from us.
				p = std::move(r);
				p.ti = t.ti;
				// E.g. "only share", which libtorrent sets after a disk problem and
				// would keep for good.
				p.flags = t.flags;
				p.trackers = t.trackers;
				p.tracker_tiers = t.tracker_tiers;
				p.url_seeds = t.url_seeds;
				p.dht_nodes = t.dht_nodes;
				p.renamed_files.clear();
				p.peers.clear();
				p.banned_peers.clear();
				// What another app may have set: a place for half files, limits of
				// its own, pieces chosen one by one (the files are what counts).
				p.name = t.name;
				p.part_file_dir.clear();
				p.piece_priorities.clear();
				p.upload_limit = t.upload_limit;
				p.download_limit = t.download_limit;
				p.max_connections = t.max_connections;
				p.max_uploads = t.max_uploads;
			}
		}
		p.save_path = save_path;
		p.flags &= ~(our_flags | lt::torrent_flags::disable_pex);
		p.flags |= lt::torrent_flags::duplicate_is_error | flags_of(flags);
		if (!s->pex) p.flags |= lt::torrent_flags::disable_pex;
		if (flags & HR_LOOK) p.flags |= lt::torrent_flags::stop_when_ready;
		if (prio != nullptr) {
			p.file_priorities.clear();
			for (size_t i = 0; i < prio_len; ++i)
				p.file_priorities.push_back(lt::download_priority_t(prio[i] > 7 ? 7 : prio[i]));
		}

		if (names != nullptr && names[0] != 0) {
			std::istringstream in(names);
			std::string line;
			for (int i = 0; i < t.ti->num_files() && std::getline(in, line); ++i) {
				if (line.empty()) continue;
				if (!stays_below(line)) { set_err(err, errlen, "bad file name"); return -1; }
				p.renamed_files[lt::file_index_t(i)] = line;
			}
		}

		lt::torrent_handle h = s->ses.add_torrent(std::move(p), ec);
		if (ec) { set_err(err, errlen, ec.message()); return -1; }
		remember(s, h, id_out);
		return 0;
	}
	catch (std::exception const& ex) { set_err(err, errlen, ex.what()); }
	catch (...) { set_err(err, errlen, "unknown error"); }
	return -1;
}

int hr_add_magnet(hr_session* s, const char* uri, const char* save_path, unsigned flags,
	char* id_out, char* err, size_t errlen)
{
	try {
		if (uri == nullptr || std::strlen(uri) > 64 * 1024) { set_err(err, errlen, "magnet link too long"); return -1; }
		lt::error_code ec;
		lt::add_torrent_params m = lt::parse_magnet_uri(uri, ec);
		if (ec) { set_err(err, errlen, "bad magnet link: " + ec.message()); return -1; }
		lt::add_torrent_params p;
		p.info_hashes = m.info_hashes;
		p.name = m.name;
		p.trackers = m.trackers;
		p.tracker_tiers = m.tracker_tiers;
		p.url_seeds = m.url_seeds;
		p.save_path = save_path;
		p.flags &= ~our_flags;
		p.flags |= lt::torrent_flags::duplicate_is_error | lt::torrent_flags::default_dont_download | flags_of(flags);
		if (!s->pex) p.flags |= lt::torrent_flags::disable_pex;
		lt::torrent_handle h = s->ses.add_torrent(std::move(p), ec);
		if (ec) { set_err(err, errlen, ec.message()); return -1; }
		remember(s, h, id_out);
		s->magnets.insert(h);
		return 0;
	}
	catch (std::exception const& ex) { set_err(err, errlen, ex.what()); }
	catch (...) { set_err(err, errlen, "unknown error"); }
	return -1;
}

int hr_block_special_addresses(hr_session* s, const char* test_exception)
{
	return hr_block_addresses(s, test_exception, nullptr, 0, nullptr, 0);
}

namespace {
uint32_t be32(uint8_t const* p) { return uint32_t(p[0]) << 24 | uint32_t(p[1]) << 16 | uint32_t(p[2]) << 8 | p[3]; }
}

int hr_block_addresses(hr_session* s, const char* test_exception,
	const uint8_t* v4, size_t n4, const uint8_t* v6, size_t n6)
{
	try {
		lt::ip_filter f;
		// The user's block list first: the rules below win where they overlap.
		for (size_t i = 0; i < n4; ++i) {
			auto const a = be32(v4 + i * 8), b = be32(v4 + i * 8 + 4);
			if (a <= b) f.add_rule(lt::address_v4(a), lt::address_v4(b), lt::ip_filter::blocked);
		}
		for (size_t i = 0; i < n6; ++i) {
			lt::address_v6::bytes_type a, b;
			std::memcpy(a.data(), v6 + i * 32, 16);
			std::memcpy(b.data(), v6 + i * 32 + 16, 16);
			if (a <= b) f.add_rule(lt::address_v6(a), lt::address_v6(b), lt::ip_filter::blocked);
		}
		char const* ranges[][2] = {
			{"0.0.0.0", "0.255.255.255"},       // "this network"
			{"10.0.0.0", "10.255.255.255"},     // private
			{"100.64.0.0", "100.127.255.255"},  // carrier-grade NAT
			{"127.0.0.0", "127.255.255.255"},   // loopback
			{"169.254.0.0", "169.254.255.255"}, // link-local
			{"172.16.0.0", "172.31.255.255"},   // private
			{"192.0.0.0", "192.0.0.255"},       // protocol assignments
			{"192.168.0.0", "192.168.255.255"}, // private (home networks)
			{"198.18.0.0", "198.19.255.255"},   // benchmarking
			{"224.0.0.0", "255.255.255.255"},   // multicast, reserved, broadcast
			{"::", "::ffff:ffff"},              // unspecified, loopback and IPv4-compatible
			{"64:ff9b::", "64:ff9b::ffff:ffff"}, // well-known NAT64
			{"64:ff9b:1::", "64:ff9b:1:ffff:ffff:ffff:ffff:ffff"}, // local-use translation
			{"2002::", "2002:ffff:ffff:ffff:ffff:ffff:ffff:ffff"}, // 6to4
			{"2001::", "2001:0:ffff:ffff:ffff:ffff:ffff:ffff"}, // Teredo
			{"::ffff:0.0.0.0", "::ffff:255.255.255.255"}, // IPv4 in IPv6 clothing
			{"fc00::", "fdff:ffff:ffff:ffff:ffff:ffff:ffff:ffff"}, // private
			{"fe80::", "febf:ffff:ffff:ffff:ffff:ffff:ffff:ffff"}, // link-local
			{"ff00::", "ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff"}, // multicast
		};
		for (auto const& r : ranges)
			f.add_rule(lt::make_address(r[0]), lt::make_address(r[1]), lt::ip_filter::blocked);
		if (test_exception != nullptr) {
			auto const one = lt::make_address_v4(test_exception);
			f.add_rule(one, one, 0);
		}
		s->ses.set_ip_filter(std::move(f));
		return 0;
	}
	catch (...) { return -1; }
}

int hr_blocked(hr_session* s, const char* addr)
{
	try {
		lt::error_code ec;
		auto const a = lt::make_address(addr, ec);
		if (ec) return -1;
		return (s->ses.get_ip_filter().access(a) & lt::ip_filter::blocked) ? 1 : 0;
	}
	catch (...) { return -1; }
}

void hr_set_lookup(hr_lookup_fn fn)
{
	try { lt::aux::honryuu_set_lookup(fn); } catch (...) {}
}

void hr_finish_lookup(uint64_t token, const uint8_t* ipv4, size_t count)
{
	try {
		std::vector<lt::address> ips;
		for (size_t i = 0; i < count; ++i) {
			lt::address_v4::bytes_type b;
			std::memcpy(b.data(), ipv4 + i * 4, 4);
			ips.push_back(lt::address_v4(b));
		}
		lt::aux::honryuu_finish_lookup(token, std::move(ips));
	}
	catch (...) {}
}

void hr_pause(hr_session* s)
{
	try { s->ses.pause(); } catch (...) {}
}

void hr_resume(hr_session* s)
{
	try { s->ses.resume(); } catch (...) {}
}

void hr_reannounce(hr_session* s)
{
	try {
		for (auto const& h : s->ses.get_torrents()) {
			h.force_reannounce(0, -1, lt::torrent_handle::ignore_min_interval);
			h.force_dht_announce();
		}
	}
	catch (...) {}
}

void hr_save_resume(hr_session* s, int only_if_needed)
{
	try {
		lt::resume_data_flags_t flags = only_if_needed
			? lt::torrent_handle::only_if_modified : lt::resume_data_flags_t{};
		for (auto const& h : s->ses.get_torrents())
			h.save_resume_data(flags);
	}
	catch (...) {}
}

void hr_report(hr_session* s)
{
	try {
		s->ses.post_torrent_updates({});
		s->ses.post_dht_stats();
		s->ses.post_session_stats();
		// At most one retry per report. Pick the oldest so a big batch
		// doesn't keep the last magnet waiting forever.
		auto& pending = s->pending_layers;
		auto const next = std::min_element(pending.begin(), pending.end(),
			[](auto const& a, auto const& b) { return a.second < b.second; });
		if (next != pending.end() && next->second <= std::chrono::steady_clock::now()) {
			auto const h = next->first;
			pending.erase(next);
			if (h.is_valid()) h.save_resume_data(lt::torrent_handle::save_info_dict);
		}
	}
	catch (...) {}
}

int hr_poll(hr_session* s, int wait_ms, hr_event_fn fn, void* ctx)
{
	try {
		if (wait_ms > 0) s->ses.wait_for_alert(lt::milliseconds(wait_ms));
		std::vector<lt::alert*> alerts;
		s->ses.pop_alerts(&alerts);
		for (lt::alert* a : alerts) {
			// One that fails (its torrent is gone) doesn't take the others with it.
			try { handle_alert(s, a, fn, ctx); } catch (...) {}
		}
		return static_cast<int>(alerts.size());
	}
	catch (...) { return -1; }
}

int hr_remove_torrent(hr_session* s, const char* id)
{
	try {
		lt::torrent_handle h = find(s, id);
		if (h.is_valid()) { s->ses.remove_torrent(h); return 0; }
	}
	catch (...) {}
	return -1;
}

int hr_inspect(const uint8_t* torrent, size_t len, hr_event_fn fn, void* ctx, char* err, size_t errlen)
{
	try {
		lt::error_code ec;
		lt::add_torrent_params t = lt::load_torrent_buffer(
			{reinterpret_cast<char const*>(torrent), static_cast<std::ptrdiff_t>(len)}, ec, limits());
		if (ec || !t.ti) { set_err(err, errlen, "bad torrent: " + ec.message()); return -1; }
		auto const& fs = t.ti->layout();
		std::string out = id_of(t.ti->info_hashes()) + "\n" + one_line(t.ti->name()) + "\n"
			+ std::to_string(t.ti->total_size()) + "\n" + (t.ti->priv() ? "1" : "0") + "\n";
		for (auto const i : fs.file_range()) {
			// Filler files keep their place, so that the numbers stay right.
			out += std::to_string(fs.pad_file_at(i) ? -1 : fs.file_size(i)) + " " + one_line(fs.file_path(i)) + "\n";
			if (out.size() > longest_list) { set_err(err, errlen, "too big"); return -1; }
		}
		std::vector<char> blob(out.begin(), out.end());
		emit(fn, ctx, "info", "", &blob);
		return 0;
	}
	catch (std::exception const& ex) { set_err(err, errlen, ex.what()); }
	catch (...) { set_err(err, errlen, "unknown error"); }
	return -1;
}

int hr_details(hr_session* s, const char* id, const char* what, hr_event_fn fn, void* ctx)
{
	try {
		lt::torrent_handle h = find(s, id);
		if (!h.is_valid()) return -1;
		std::string const w = what;
		std::string out;
		if (w == "files") {
			auto const ti = h.torrent_file();
			if (ti) {
				auto const& fs = ti->layout();
				auto const named = h.get_renamed_files();
				auto const done = h.file_progress(lt::torrent_handle::piece_granularity);
				auto const prio = h.get_file_priorities();
				for (auto const i : fs.file_range()) {
					size_t const n = static_cast<size_t>(static_cast<int>(i));
					out += std::to_string(fs.pad_file_at(i) ? -1 : fs.file_size(i))
						+ " " + std::to_string(n < done.size() ? done[n] : 0)
						+ " " + std::to_string(n < prio.size() ? static_cast<int>(static_cast<std::uint8_t>(prio[n])) : 4)
						+ " " + one_line(named.file_path(fs, i)) + "\n";
					if (out.size() > longest_list) { out.clear(); break; }
				}
			}
		}
		else if (w == "trackers") {
			for (auto const& t : h.trackers()) {
				// The best of its connections counts: there's one per address and version.
				std::string state = "waiting", msg;
				int people = -1;
				for (auto const& e : t.endpoints) {
					for (auto const v : {lt::protocol_version::V1, lt::protocol_version::V2}) {
						auto const& ih = e.info_hashes[v];
						people = std::max(people, std::max(ih.scrape_complete, 0) + std::max(ih.scrape_incomplete, 0));
						if (ih.updating) { if (state != "works") state = "asking"; }
						else if (ih.last_error) {
							if (state == "waiting") state = "fails";
							if (msg.empty()) msg = ih.message.empty() ? ih.last_error.message() : ih.message;
						}
						else if (ih.start_sent) state = "works";
					}
				}
				out += state + " " + std::to_string(people) + " " + host_of(t.url) + " "
					+ (state == "works" ? "" : one_line(msg).substr(0, 300)) + "\n";
			}
		}
		else if (w == "people") {
			std::vector<lt::peer_info> all;
			h.get_peer_info(all);
			for (auto const& p : all) {
				if (p.flags & (lt::peer_info::handshake | lt::peer_info::connecting)) continue;
				std::string f;
				f += (p.flags & lt::peer_info::outgoing_connection) ? 'o' : 'i';
				f += (p.flags & (lt::peer_info::rc4_encrypted | lt::peer_info::plaintext_encrypted)) ? 'e' : '-';
				f += (p.flags & lt::peer_info::utp_socket) ? 'u' : 't';
				out += std::to_string(p.progress_ppm) + " " + std::to_string(p.payload_down_speed) + " "
					+ std::to_string(p.payload_up_speed) + " " + f + " " + one_line(p.client).substr(0, 100) + "\n";
			}
		}
		else return -1;
		std::vector<char> blob(out.begin(), out.end());
		emit(fn, ctx, w.c_str(), id, &blob);
		return 0;
	}
	catch (...) {}
	return -1;
}

int hr_paths(hr_session* s, const char* id, const uint32_t* files, size_t count, hr_event_fn fn, void* ctx)
{
	try {
		lt::torrent_handle h = find(s, id);
		if (!h.is_valid()) return -1;
		auto const ti = h.torrent_file();
		if (!ti) return -1;
		auto const& fs = ti->layout();
		auto const named = h.get_renamed_files();
		std::string out;
		for (size_t i = 0; i < count; ++i) {
			if (files[i] < static_cast<uint32_t>(fs.num_files()))
				out += one_line(named.file_path(fs, lt::file_index_t(static_cast<int>(files[i]))));
			out += "\n";
		}
		std::vector<char> const blob(out.begin(), out.end());
		emit(fn, ctx, "paths", id, &blob);
		return 0;
	}
	catch (...) {}
	return -1;
}

int hr_command(hr_session* s, const char* id, const char* what, unsigned arg)
{
	try {
		lt::torrent_handle h = find(s, id);
		if (!h.is_valid()) return -1;
		std::string const w = what;
		if (w == "flags") {
			// Back into the queue: libtorrent decides when it starts. One that
			// already runs under the queue keeps running.
			// One that still looks (HR_LOOK) goes on looking and stops then.
			auto const want = flags_of(arg);
			if ((want & lt::torrent_flags::auto_managed) && (h.flags() & lt::torrent_flags::auto_managed))
				h.set_flags(want, lt::torrent_flags::sequential_download);
			else
				h.set_flags(want, our_flags);
			if (!(arg & HR_PAUSED))
			{
				// After a disk problem libtorrent only shares; "Start" tries again.
				h.unset_flags(lt::torrent_flags::upload_mode);
				h.clear_error();
			}
		}
		else if (w == "recheck") h.force_recheck();
		else if (w == "top") h.queue_position_top();
		else if (w == "up") h.queue_position_up();
		else if (w == "down") h.queue_position_down();
		else if (w == "bottom") h.queue_position_bottom();
		else if (w == "ask") { h.force_reannounce(); h.force_dht_announce(); }
		else if (w == "name") {
			auto const ti = h.torrent_file();
			if (!ti) return -1;
			auto const named = h.get_renamed_files();
			auto const done = h.file_progress(lt::torrent_handle::piece_granularity);
			for (auto const i : ti->layout().file_range()) {
				std::string const name = named.file_path(ti->layout(), i);
				size_t const n = static_cast<size_t>(static_cast<int>(i));
				if (name.size() > unfinished.size() && n < done.size() && done[n] == ti->layout().file_size(i)
					&& name.compare(name.size() - unfinished.size(), unfinished.size(), unfinished) == 0)
					h.rename_file(i, name.substr(0, name.size() - unfinished.size()));
			}
		}
		else if (w == "torrent") h.save_resume_data(lt::torrent_handle::save_info_dict);
		else return -1;
		return 0;
	}
	catch (...) {}
	return -1;
}

int hr_set_priorities(hr_session* s, const char* id, const uint8_t* prio, size_t len)
{
	try {
		lt::torrent_handle h = find(s, id);
		if (!h.is_valid()) return -1;
		std::vector<lt::download_priority_t> v;
		for (size_t i = 0; i < len; ++i) v.push_back(lt::download_priority_t(prio[i] > 7 ? 7 : prio[i]));
		h.prioritize_files(v);
		return 0;
	}
	catch (...) {}
	return -1;
}

int hr_connect_peer(hr_session* s, const char* id, const char* ip, int port)
{
	try {
		lt::error_code ec;
		lt::address addr = lt::make_address(ip, ec);
		if (ec) return -1;
		lt::torrent_handle h = find(s, id);
		if (h.is_valid()) {
			h.connect_peer(lt::tcp::endpoint(addr, static_cast<unsigned short>(port)));
			return 0;
		}
	}
	catch (...) {}
	return -1;
}

void hr_session_free(hr_session* s)
{
	try { delete s; } catch (...) {}
}

int hr_make_torrent(const char* path, int piece_size, uint8_t** out, size_t* out_len,
	char* err, size_t errlen)
{
	try {
		std::string p = path;
		while (!p.empty() && (p.back() == '\\' || p.back() == '/')) p.pop_back();
		auto slash = p.find_last_of("\\/");
		std::string parent = slash == std::string::npos ? "." : p.substr(0, slash);
		lt::create_torrent t(lt::list_files(p), piece_size);
		lt::set_piece_hashes(t, parent);
		t.set_creator("");
		std::vector<char> buf = t.generate_buf();
		auto* mem = static_cast<uint8_t*>(std::malloc(buf.size()));
		if (mem == nullptr) { set_err(err, errlen, "out of memory"); return -1; }
		std::memcpy(mem, buf.data(), buf.size());
		*out = mem;
		*out_len = buf.size();
		return 0;
	}
	catch (std::exception const& ex) { set_err(err, errlen, ex.what()); }
	catch (...) { set_err(err, errlen, "unknown error"); }
	return -1;
}

void hr_free_buf(uint8_t* p)
{
	std::free(p);
}

int hr_make_torrent_for(const char* path, const char* trackers, const char* web_seeds,
	int is_private, hr_progress_fn progress, void* ctx,
	uint8_t** out, size_t* out_len, char* err, size_t errlen)
{
	try {
		std::string p = path;
		while (!p.empty() && (p.back() == '\\' || p.back() == '/')) p.pop_back();
		auto slash = p.find_last_of("\\/");
		std::string parent = slash == std::string::npos ? "." : p.substr(0, slash);
		// Links were refused before (making.rs). One that turns up meanwhile is never written
		// into the torrent as a link (that would tell where it points): it's read like a file,
		// and the box may read nothing outside the download folder.
		lt::create_torrent t(lt::list_files(p), 0);
		auto lines = [](const char* text, auto&& each) {
			if (text == nullptr) return;
			std::istringstream in(text);
			std::string l;
			while (std::getline(in, l)) {
				while (!l.empty() && (l.back() == '\r' || l.back() == ' ')) l.pop_back();
				if (!l.empty()) each(l);
			}
		};
		int tier = 0;
		lines(trackers, [&](std::string const& l) { t.add_tracker(l, tier++); });
		lines(web_seeds, [&](std::string const& l) { t.add_url_seed(l); });
		t.set_priv(is_private != 0);
		t.set_creator("");
		auto const total = static_cast<uint32_t>(t.num_pieces());
		lt::error_code ec;
		// Stopping never throws out of set_piece_hashes: its disk threads read the next pieces
		// with what lies on its stack, and that would be gone under them. They are ended first,
		// then it comes back by itself, as after a read error.
		lt::disk_interface* disk = nullptr;
		bool stopped = false;
		lt::set_piece_hashes(t, parent, lt::settings_pack(),
			[&](lt::io_context& ios, lt::settings_interface const& sett, lt::counters& cnt) {
				auto d = lt::default_disk_io_constructor(ios, sett, cnt);
				disk = d.get();
				return d;
			},
			[&](lt::piece_index_t i) {
				if (stopped || progress == nullptr) return;
				if (progress(ctx, static_cast<uint32_t>(static_cast<int>(i)) + 1, total) == 0) return;
				stopped = true;
				disk->abort(true);
			}, ec);
		if (stopped) { set_err(err, errlen, "stopped"); return -1; }
		if (ec) { set_err(err, errlen, ec.message()); return -1; }
		std::vector<char> buf = t.generate_buf();
		auto* mem = static_cast<uint8_t*>(std::malloc(buf.size()));
		if (mem == nullptr) { set_err(err, errlen, "out of memory"); return -1; }
		std::memcpy(mem, buf.data(), buf.size());
		*out = mem;
		*out_len = buf.size();
		return 0;
	}
	catch (std::exception const& ex) { set_err(err, errlen, ex.what()); }
	catch (...) { set_err(err, errlen, "unknown error"); }
	return -1;
}

} // extern "C"
