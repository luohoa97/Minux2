// Uses what programs in C++ expect of their library. It must say the same on Linux.
#include <algorithm>
#include <chrono>
#include <filesystem>
#include <fstream>
#include <functional>
#include <iomanip>
#include <iostream>
#include <locale>
#include <map>
#include <memory>
#include <mutex>
#include <random>
#include <regex>
#include <sstream>
#include <stdexcept>
#include <string>
#include <thread>
#include <typeinfo>
#include <vector>
#include <cmath>
#include <condition_variable>
#include <future>
#include <format>

struct Loud {
    std::string name;
    explicit Loud(std::string n) : name(std::move(n)) { std::cout << "+" << name << " "; }
    ~Loud() { std::cout << "-" << name << (name == "global" ? "\n" : " ") << std::flush; }
};
struct Shape { virtual ~Shape() = default; virtual double area() const = 0; };
struct Circle : Shape { double r = 2; double area() const override { return M_PI * r * r; } };
struct Square : virtual Shape { double s = 3; double area() const override { return s * s; } };

// Programs may bring their own version of a function from the C library.
extern "C" int strverscmp(const char *, const char *) { return 42; }

static Loud global("global");
thread_local std::unique_ptr<Loud> own;

static int deep(int n) {
    Loud here("d" + std::to_string(n));
    if (n == 0) return std::vector<int>{1, 2, 3}.at(7);
    return deep(n - 1) + 1;
}

static void check(const char *what, bool right) {
    if (!right) {
        std::cout << "WRONG: " << what << std::endl;
        std::_Exit(1);
    }
    std::cout << what << std::endl;
}

static void exceptions() {
    bool caught = false;
    try {
        deep(2);
    } catch (const std::out_of_range &) {
        caught = true;
    }
    std::cout << "\n";
    check("an exception destroys what it leaves", caught);

    std::string text;
    try {
        try {
            throw 7;
        } catch (...) {
            std::throw_with_nested(std::runtime_error("outer"));
        }
    } catch (const std::exception &outer) {
        text = outer.what();
        try {
            std::rethrow_if_nested(outer);
        } catch (int inner) {
            text += std::to_string(inner);
        }
    }
    check("nested exceptions", text == "outer7");

    int count = 0;
    for (int i = 0; i < 1000; i++)
        try {
            throw i;
        } catch (int) {
            count++;
        }
    check("many exceptions", count == 1000);
}

static void types() {
    std::vector<std::unique_ptr<Shape>> shapes;
    shapes.push_back(std::make_unique<Circle>());
    shapes.push_back(std::make_unique<Square>());
    check("dynamic_cast", dynamic_cast<Circle *>(shapes[0].get()) != nullptr &&
                              dynamic_cast<Circle *>(shapes[1].get()) == nullptr);
    const Shape &second = *shapes[1];
    check("typeid", typeid(second) == typeid(Square));
}

static void numbers() {
    std::ostringstream out;
    out << std::fixed << std::setprecision(3) << std::sin(1.0) << ' ' << std::pow(2.0, 0.5) << ' '
        << std::hex << 255 << std::dec << ' ' << std::defaultfloat << 1e100;
    check("numbers in a stream", out.str() == "0.841 1.414 ff 1e+100");
    double read = 0;
    std::istringstream("2.5e3") >> read;
    check("a number from a stream", read == 2500);
    check("std::format", std::format("{:>6.2f}|{:#x}|{}", 3.14159, 255, 0.1) == "  3.14|0xff|0.1");
    std::mt19937 generator(42);
    check("random numbers with a seed", generator() == 1608637542u);
    std::random_device device;
    check("random numbers", device() != device() || device() != device());
}

static void threads() {
    std::mutex mutex;
    std::condition_variable changed;
    int turn = 0;
    std::vector<std::thread> all;
    for (int i = 0; i < 4; i++)
        all.emplace_back([&, i] {
            std::unique_lock lock(mutex);
            changed.wait(lock, [&] { return turn == i; });
            // The end of the thread destroys it.
            own = std::make_unique<Loud>("t" + std::to_string(i));
            turn++;
            changed.notify_all();
        });
    for (auto &thread : all)
        thread.join();
    std::cout << "\n";
    check("threads take turns", turn == 4);

    auto result = std::async(std::launch::async, []() -> int { throw std::logic_error("no"); });
    bool caught = false;
    try {
        result.get();
    } catch (const std::logic_error &) {
        caught = true;
    }
    check("an exception from a thread", caught);

    using namespace std::chrono_literals;
    auto start = std::chrono::steady_clock::now();
    std::this_thread::sleep_for(20ms);
    check("a clock", std::chrono::steady_clock::now() - start >= 20ms);
}

static void text() {
    std::smatch match;
    std::string name = "minux 0.1.0";
    check("a regular expression", std::regex_search(name, match, std::regex(R"((\d+)\.(\d+))")) &&
                                      match[1] == "0" && match[2] == "1");
    std::map<std::string, int> words;
    std::istringstream in("a b a c a b");
    for (std::string word; in >> word;)
        words[word]++;
    check("a map", words.size() == 3 && words["a"] == 3);
}

static void files() {
    namespace fs = std::filesystem;
    const char *home = std::getenv("HOME");
    fs::path directory = fs::path(home ? home : ".") / ".cxx-test";
    fs::create_directories(directory);
    fs::path path = directory / "file.txt";
    std::ofstream(path) << "line " << 12.5 << "\n";
    std::string line;
    std::getline(std::ifstream(path), line);
    check("a file", line == "line 12.5" && fs::file_size(path) == 10);
    check("a directory", std::distance(fs::directory_iterator(directory), {}) == 1);
    fs::remove(path);
    check("a file that is gone", !fs::exists(path));
    bool caught = false;
    try {
        std::ifstream missing;
        missing.exceptions(std::ios::failbit);
        missing.open(path);
    } catch (const std::ios_base::failure &) {
        caught = true;
    }
    check("a file that was never there", caught);
}

int main() {
    std::cout << "\n";
    exceptions();
    types();
    numbers();
    threads();
    text();
    files();
    check("its own version of a C function", strverscmp("a", "a") == 42);
    std::cout << "the end\n";
}
