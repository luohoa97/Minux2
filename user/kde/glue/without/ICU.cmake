# CMake's own search also wants ICU's tools and its data, which our `icu` doesn't have.
find_library(MINUX_ICU icuuc REQUIRED)
find_path(MINUX_ICU_HEADERS unicode/ubidi.h REQUIRED)
foreach(minux_name uc i18n)
    add_library(ICU::${minux_name} INTERFACE IMPORTED)
    target_link_libraries(ICU::${minux_name} INTERFACE ${MINUX_ICU})
    target_include_directories(ICU::${minux_name} INTERFACE ${MINUX_ICU_HEADERS})
endforeach()
