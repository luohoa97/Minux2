// The program opens this one while it runs.
#include "first.h"
#include <iostream>

static struct Global {
    Global() { std::cout << "+second\n"; }
    ~Global() { std::cout << "-second\n"; }
} global;

static thread_local int own = 30;
static thread_local std::string own_text = "text";

extern "C" int add(int number) {
    own += number;
    own_text += "!";
    return own + count() * 1000;
}

extern "C" int length() { return static_cast<int>(own_text.size()); }

extern "C" void fail_in_second() { fail("from second"); }

extern "C" int in_second = 99;
