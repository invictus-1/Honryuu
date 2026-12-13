// Step 3, the attack test: the real wall and libtorrent with the app's
// settings, but on this PC's loopback only, facing scripts/attack-live.py.
//   attack_live <torrent folder> <save folder> <port> <seconds> <filter 1|0> <settings file>
#include "../wall.h"
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <exception>
#include <filesystem>
#include <fstream>
#include <iterator>
#include <map>
#include <mutex>
#include <set>
#include <string>
#include <typeinfo>
#include <vector>

static std::mutex g_m;
static std::map<std::string, int> g_names;

// Any name is "found": *.trap.test is an address the filter must refuse,
// everything else is the attacker on 127.0.0.1.
static void lookup(uint64_t token, const char* host)
{
	std::string h(host);
	bool const trap = h.find("trap.test") != std::string::npos;
	{ std::lock_guard<std::mutex> l(g_m); ++g_names[trap ? "trap" : "attacker"]; }
	uint8_t const a[4] = {127, 0, 0, uint8_t(trap ? 2 : 1)};
	hr_finish_lookup(token, a, 1);
}

static std::map<std::string, long> g_events, g_ends;
static void event(void*, const char* kind, const char* text, const uint8_t*, size_t)
{
	++g_events[kind];
	if (!std::strcmp(kind, "peer_end")) ++g_ends[text];
	if (!std::strcmp(kind, "listen_fail") || !std::strcmp(kind, "listen_ok") || !std::strcmp(kind, "file_error") || !std::strcmp(kind, "torrent_error"))
		{ std::printf("%s %s\n", kind, text); }
}

extern "C" void __sanitizer_print_stack_trace();
static void died()
{
	try { if (auto e = std::current_exception()) std::rethrow_exception(e); std::printf("TERMINATE without exception\n"); }
	catch (std::exception const& e) { std::printf("TERMINATE: %s: %s\n", typeid(e).name(), e.what()); }
	catch (...) { std::printf("TERMINATE: unknown\n"); }
	std::fflush(stdout);
	__sanitizer_print_stack_trace();
	std::_Exit(98);
}

int main(int argc, char** argv)
{
	std::setvbuf(stdout, nullptr, _IONBF, 0);
	std::set_terminate(died);
	if (argc != 7) return 2;
	namespace fs = std::filesystem;
	fs::path const in = fs::u8path(argv[1]);
	std::string const save = argv[2];
	int const seconds = std::atoi(argv[4]);
	std::ifstream sf(fs::u8path(argv[6]), std::ios::binary);
	std::string settings((std::istreambuf_iterator<char>(sf)), {});
	char err[512] = "";
	hr_session* s = hr_session_new(settings.c_str(), err, sizeof err);
	if (!s) { std::printf("no session: %s\n", err); return 3; }
	hr_set_lookup(lookup);
	if (std::atoi(argv[5])) hr_block_special_addresses(s, "127.0.0.1");
	std::set<std::string> seen;
	std::vector<std::string> ids;
	auto const end = std::chrono::steady_clock::now() + std::chrono::seconds(seconds);
	auto beat = std::chrono::steady_clock::now();
	int ok = 0, refused = 0;
	while (std::chrono::steady_clock::now() < end && !fs::exists(in / "stop")) {
		for (auto const& e : fs::directory_iterator(in)) {
			std::string const ext = e.path().extension().string();
			if ((ext != ".torrent" && ext != ".magnet") || !seen.insert(e.path().filename().string()).second) continue;
			std::ifstream f(e.path(), std::ios::binary);
			std::string b((std::istreambuf_iterator<char>(f)), {});
			char id[65] = ""; err[0] = 0;
			int const r = ext == ".torrent"
				? hr_add_torrent(s, reinterpret_cast<uint8_t const*>(b.data()), b.size(), nullptr, 0, save.c_str(), HR_FORCED, nullptr, 0, nullptr, id, err, sizeof err)
				: hr_add_magnet(s, b.c_str(), save.c_str(), HR_FORCED, id, err, sizeof err);
			if (ext == ".torrent") hr_inspect(reinterpret_cast<uint8_t const*>(b.data()), b.size(), event, nullptr, err, sizeof err);
			if (r == 0) ids.push_back(id);
			(r == 0 ? ok : refused)++;
			std::printf("%s %s %s\n", r == 0 ? "added" : "refused", e.path().filename().string().c_str(), r == 0 ? id : err);
		}
		hr_poll(s, 100, event, nullptr);
		if (std::chrono::steady_clock::now() - beat > std::chrono::seconds(5)) {
			beat = std::chrono::steady_clock::now();
			// What the window asks for, and a few of its buttons.
			hr_report(s);
			for (size_t i = 0; i < ids.size(); ++i) {
				char const* t = ids[i].c_str();
				for (char const* w : {"files", "trackers", "people"}) hr_details(s, t, w, event, nullptr);
				if (std::rand() % 8 == 0) hr_command(s, t, "torrent", 0);
				if (std::rand() % 8 == 0) hr_command(s, t, std::rand() % 2 ? "top" : "down", 0);
				if (std::rand() % 16 == 0) hr_command(s, t, "flags", HR_FORCED | (std::rand() % 2 ? HR_IN_ORDER : 0));
				uint8_t const prio[3] = {4, 0, 7};
				if (std::rand() % 32 == 0) hr_set_priorities(s, t, prio, 1 + std::rand() % 3);
			}
			std::printf("alive\n"); std::fflush(stdout);
		}
	}
	std::printf("torrents: %d added, %d refused\nevents:", ok, refused);
	for (auto const& [k, v] : g_events) std::printf(" %s=%ld", k.c_str(), v);
	for (auto const& [k, v] : g_ends) std::printf("\nend %ld %s", v, k.c_str());
	std::printf("\nnames:");
	for (auto const& [k, v] : g_names) std::printf(" %s=%d", k.c_str(), v);
	std::printf("\nclosing\n"); std::fflush(stdout);
	hr_session_free(s);
	std::printf("CLEAN-END\n");
	return 0;
}
