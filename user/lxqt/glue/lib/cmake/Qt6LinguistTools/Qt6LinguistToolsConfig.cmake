# LXQt and other programs ask for Qt's translation tools. Until we translate something,
# there are none, and these do nothing.
set(Qt6LinguistTools_FOUND TRUE)

foreach(prefix qt qt6)
    cmake_language(EVAL CODE "
        function(${prefix}_add_translation)
        endfunction()
        function(${prefix}_add_translations)
        endfunction()
    ")
endforeach()
