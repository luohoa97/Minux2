#include "first.h"
#include <iostream>

// It must start and end once, in the right order.
static struct Global {
    Global() { std::cout << "+first\n"; }
    ~Global() { std::cout << "-first\n"; }
} global;

int counter = 5;
alignas(64) thread_local int of_thread = 7;

Problem::~Problem() = default;
Shape::~Shape() = default;

int count() { return ++counter; }
int twice(int number) { return 2 * number; }
Function address_of_twice() { return twice; }
void fail(const std::string &why) { throw Problem(why); }
int corners_of(const Shape &shape) { return shape.corners(); }

bool catches(void (*function)()) {
    try {
        function();
    } catch (const Problem &) {
        return true;
    }
    return false;
}
