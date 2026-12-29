# The same for Flex 2.6.4. See `BISON.cmake`.
macro(flex_target name input output)
    minux_generated(FLEX ${name} "${output}")
endmacro()
macro(add_flex_bison_dependency)
endmacro()
