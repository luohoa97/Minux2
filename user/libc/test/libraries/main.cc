// Runs on Minux and says what doesn't work. Its libraries are beside this file.
#include "first.h"
#include <cstdlib>
#include <dlfcn.h>
#include <iostream>
#include <thread>

static void check(const char *what, bool works) {
    if (!works) {
        std::cout << "WRONG: " << what << "\n";
        std::_Exit(1);
    }
}

struct Square : Shape {
    int corners() const override { return 4; }
};

template <typename T> static T find(void *library, const char *name) {
    void *address = dlsym(library, name);
    check(name, address != nullptr);
    return reinterpret_cast<T>(address);
}

static void linked() {
    check("a variable for both", counter == 5 && count() == 6 && counter == 6);
    counter = 10;
    check("the same the other way", count() == 11);
    Function own = twice;
    check("one address for a function", own == address_of_twice() && own(4) == 8);
    check("a class with its base in the library", corners_of(Square()) == 4);
    bool caught = false;
    try {
        fail("on purpose");
    } catch (const Problem &problem) {
        caught = problem.what() == std::string("on purpose");
    }
    check("an exception from the library", caught);
    check("an exception from the program", catches([] { throw Problem("ours"); }));
    of_thread = 8;
    int other = 0;
    std::thread([&] { other = of_thread++; }).join();
    check("a variable for each thread", other == 7 && of_thread == 8);
    check("its alignment", reinterpret_cast<size_t>(&of_thread) % 64 == 0);
}

static void opened() {
    check("a missing library", dlopen("libmissing.so", RTLD_NOW) == nullptr);
    const char *error = dlerror();
    check("why", error && std::string(error).find("libmissing.so") != std::string::npos);
    check("only once", dlerror() == nullptr);
    check("not there yet", !dlopen("libtest-second.so", RTLD_NOW | RTLD_NOLOAD));
    check("not in the program", !dlsym(RTLD_DEFAULT, "add"));

    void *second = dlopen("libtest-second.so", RTLD_NOW);
    if (!second)
        std::cout << dlerror() << "\n";
    check("opening", second != nullptr);
    check("twice", dlopen("/usr/lib/libtest-second.so", RTLD_NOW) == second);
    auto add = find<int (*)(int)>(second, "add");
    auto length = find<int (*)()>(second, "length");
    check("calling it", add(1) == 12031 && counter == 12);
    int other = 0;
    std::thread([&] {
        other = add(5) % 1000;
        other += 100 * length();
    }).join();
    check("variables of a new thread", other == 535);
    check("variables of this thread", add(1) % 1000 == 32 && length() == 6);
    check("a variable in it", *find<int *>(second, "in_second") == 99);
    check("what it needs", find<Function>(second, "_Z5twicei")(4) == 8);
    check("still not for all", !dlsym(RTLD_DEFAULT, "add"));
    dlopen("libtest-second.so", RTLD_NOW | RTLD_GLOBAL);
    check("now for all", dlsym(RTLD_DEFAULT, "add"));
    check("a path that isn't allowed", !dlopen("/var/home/libtest-second.so", RTLD_NOW));
    check("an exception through both", catches(find<void (*)()>(second, "fail_in_second")));

    Dl_info info;
    check("where a function is", dladdr(reinterpret_cast<void *>(add), &info) != 0);
    check("its name", std::string(info.dli_sname) == "add");
    check("closing", dlclose(second) == 0);
}

int main() {
    std::cout << "\n";
    linked();
    opened();
    std::cout << "the end\n";
}
