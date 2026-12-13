// Step 3, the attack test. One program per target (see CMakeLists.txt), built
// with Microsoft's address checker and fuzzer. Opens no network connections.
#include <libtorrent/bdecode.hpp>
#include <libtorrent/load_torrent.hpp>
#include <libtorrent/magnet_uri.hpp>
#include <libtorrent/read_resume_data.hpp>
#include <libtorrent/write_resume_data.hpp>
#include <libtorrent/torrent_info.hpp>
#include <libtorrent/aux_/http_parser.hpp>
#include <libtorrent/aux_/http_tracker_connection.hpp>

#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <string>

namespace lt = libtorrent;

// Keep in step with limits() in wall.cpp.
static lt::load_torrent_limits limits()
{
	lt::load_torrent_limits l;
	l.max_buffer_size = 32 * 1024 * 1024;
	l.max_pieces = 0x200000;
	l.max_decode_depth = 100;
	l.max_decode_tokens = 3000000;
	return l;
}

[[maybe_unused]] static void bad(char const* why, std::string const& p)
{
	std::fprintf(stderr, "ESCAPE: %s: [%s]\n", why, p.c_str());
	std::abort();
}

// Every file must stay strictly below the download folder and mean the same
// thing to Windows as it does to us.
[[maybe_unused]] static void check_names(lt::torrent_info const& ti)
{
	std::string const root = "C:\\hr-root\\dl";
	auto const& fs = ti.layout();
	for (auto const i : fs.file_range()) {
		std::string const p = fs.file_path(i, root);
		if (p.compare(0, root.size() + 1, root + "\\") != 0) bad("not below the folder", p);
		std::string rest = p.substr(root.size() + 1);
		if (rest.empty()) bad("empty name", p);
		std::size_t a = 0;
		while (a <= rest.size()) {
			std::size_t b = rest.find('\\', a);
			if (b == std::string::npos) b = rest.size();
			std::string const e = rest.substr(a, b - a);
			if (e.empty()) bad("empty part", p);
			if (e == "." || e == "..") bad("dots", p);
			{
				std::string stem = e.substr(0, e.find('.'));
				for (auto& c : stem) if (c >= 'A' && c <= 'Z') c = char(c + 32);
				while (!stem.empty() && stem.back() == ' ') stem.pop_back();
				if (stem == "con" || stem == "nul" || stem == "aux" || stem == "prn" || stem == "com1" || stem == "lpt9" || stem == "conin$") bad("device name", p);
			}
			if (e.back() == '.' || e.back() == ' ') bad("ends in dot or space", p);
			for (unsigned char c : e)
				if (c < 32 || c == ':' || c == '/' || c == '*' || c == '?' || c == '"' || c == '<' || c == '>' || c == '|')
					bad("forbidden character", p);
			a = b + 1;
		}
	}
}

extern "C" int LLVMFuzzerTestOneInput(uint8_t const* data, size_t size)
{
	lt::span<char const> const in(reinterpret_cast<char const*>(data), static_cast<std::ptrdiff_t>(size));
	lt::error_code ec;
	// Proof that a memory error is really caught: only with HR_SELFTEST
	// set, because the fuzzer guessed a secret word within minutes.
	static bool const selftest = std::getenv("HR_SELFTEST") != nullptr;
	if (selftest && size == 16) {
		char volatile* small = new char[4];
		char volatile c = small[size];
		(void)c;
	}
#if defined FUZZ_TORRENT
	try {
		auto p = lt::load_torrent_buffer(in, ec, limits());
		if (!ec && p.ti) check_names(*p.ti);
	} catch (std::exception const&) {}
#elif defined FUZZ_RESUME
	try { auto p = lt::read_resume_data(in, ec, limits()); if (!ec) (void)lt::write_resume_data_buf(p); }
	catch (std::exception const&) {}
#elif defined FUZZ_MAGNET
	try {
		auto p = lt::parse_magnet_uri({in.data(), std::size_t(in.size())}, ec);
		if (!ec) (void)lt::make_magnet_uri(p);
	} catch (std::exception const&) {}
#elif defined FUZZ_TRACKER
	if (size < 1) return 0;
	try {
		lt::aux::tracker_request_flags_t f{};
		if (data[0] & 1) f |= lt::aux::tracker_request::scrape_request;
		(void)lt::aux::parse_tracker_response(in.subspan(1), ec, f, lt::sha1_hash("aaaaaaaaaaaaaaaaaaaa"));
	} catch (std::exception const&) {}
#elif defined FUZZ_HTTP
	// What a tracker or web seed answers, cut into pieces at random places.
	try {
		lt::aux::http_parser p;
		std::ptrdiff_t at = 0; bool err = false;
		while (at < in.size() && !err) {
			at += 1 + static_cast<unsigned char>(in[at]);
			if (at > in.size()) at = in.size();
			p.incoming(in.first(at), err);
			if (!err && p.header_finished()) {
				auto const body = p.get_body();
				std::string copy(body.data(), std::size_t(body.size()));
				if (p.chunked_encoding()) (void)p.collapse_chunk_headers(lt::span<char>(copy));
			}
		}
	} catch (std::exception const&) {}
#else
#error no target
#endif
	return 0;
}
