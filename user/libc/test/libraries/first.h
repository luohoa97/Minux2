// What both the program and the other library use of the first one.
#pragma once
#include <stdexcept>
#include <string>

struct Problem : std::runtime_error {
    using std::runtime_error::runtime_error;
    ~Problem() override;
};

struct Shape {
    virtual ~Shape();
    virtual int corners() const = 0;
};

using Function = int (*)(int);

extern int counter;
extern thread_local int of_thread;

int count();
int twice(int number);
Function address_of_twice();
[[noreturn]] void fail(const std::string &why);
int corners_of(const Shape &shape);
bool catches(void (*function)());
