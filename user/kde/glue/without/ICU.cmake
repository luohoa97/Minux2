# CMake's own search also wants ICU's tools and its data, which our `icu` doesn't have.
foreach(minux_name uc i18n)
    add_library(ICU::${minux_name} INTERFACE IMPORTED)
    target_link_libraries(ICU::${minux_name} INTERFACE icuuc)
endforeach()
