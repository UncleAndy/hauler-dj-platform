# Controller emulator: a separate service application that presents a Mixxx MIDI mapping as a
# virtual ALSA MIDI controller, draws the controller picture fetched at build time, and turns
# mouse input on the control surface into MIDI messages.
find_package(Qt6 6.8 REQUIRED COMPONENTS Quick Svg)
find_package(PkgConfig REQUIRED)
pkg_check_modules(ALSA REQUIRED IMPORTED_TARGET alsa)

qt_standard_project_setup(REQUIRES 6.8)

set(EMU_IMAGE_DIR "${CMAKE_CURRENT_BINARY_DIR}/controller-images")
include("${CMAKE_CURRENT_SOURCE_DIR}/cmake/fetch_controller_images.cmake")
fetch_controller_images(
    "${CMAKE_CURRENT_SOURCE_DIR}/cmake/controller-images.txt"
    "${EMU_IMAGE_DIR}"
    EMU_IMAGE_FILES
)

qt_add_executable(dj-controller-emu
    src/main.cpp
    src/MixxxMapping.cpp
    src/MixxxMapping.h
    src/EmulatorModel.cpp
    src/EmulatorModel.h
    src/AlsaMidi.cpp
    src/AlsaMidi.h
)

qt_add_qml_module(dj-controller-emu
    URI HaulerDj.ControllerEmu
    VERSION 1.0
    QML_FILES
        qml/Main.qml
        qml/ControlHotspot.qml
)

target_include_directories(dj-controller-emu PRIVATE
    ${CMAKE_CURRENT_SOURCE_DIR}/src)

target_link_libraries(dj-controller-emu PRIVATE
    Qt6::Quick
    Qt6::Svg
    PkgConfig::ALSA)

target_compile_options(dj-controller-emu PRIVATE -Wall -Wextra -Werror=format)

if (EMU_IMAGE_FILES)
    qt_add_resources(dj-controller-emu "controllerimages"
        PREFIX "/controller-images"
        BASE "${EMU_IMAGE_DIR}"
        FILES ${EMU_IMAGE_FILES}
    )
endif ()

# Locally authored vector illustrations (redrawn from high-quality reference
# photos/manuals) override the build-time fetched pictures for those controllers.
file(GLOB EMU_LOCAL_IMAGE_FILES CONFIGURE_DEPENDS "${CMAKE_CURRENT_SOURCE_DIR}/assets/*.svg")
if (EMU_LOCAL_IMAGE_FILES)
    qt_add_resources(dj-controller-emu "controllerlocalimages"
        PREFIX "/controller-images"
        BASE "${CMAKE_CURRENT_SOURCE_DIR}/assets"
        FILES ${EMU_LOCAL_IMAGE_FILES}
    )
endif ()

file(GLOB EMU_LAYOUT_FILES CONFIGURE_DEPENDS "${CMAKE_CURRENT_SOURCE_DIR}/layouts/*.json")
if (EMU_LAYOUT_FILES)
    qt_add_resources(dj-controller-emu "controllerlayouts"
        PREFIX "/layouts"
        BASE "${CMAKE_CURRENT_SOURCE_DIR}/layouts"
        FILES ${EMU_LAYOUT_FILES}
    )
endif ()

set_target_properties(dj-controller-emu PROPERTIES
    WIN32_EXECUTABLE ON
    MACOSX_BUNDLE OFF
)
