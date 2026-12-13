cmake_minimum_required(VERSION 3.22)
project(dmon-camera VERSION 0.1.0 LANGUAGES CXX)
include(CTest)
include(GNUInstallDirs)
find_package(Qt6 6.9 REQUIRED COMPONENTS Widgets Multimedia MultimediaWidgets Concurrent)
find_package(ZXing 3 REQUIRED)
qt_standard_project_setup()
find_program(CARGO_EXECUTABLE cargo REQUIRED)
find_program(RUSTC_EXECUTABLE rustc REQUIRED)
set(camera_rust_manifest "${CMAKE_CURRENT_SOURCE_DIR}/rust/Cargo.toml")
set(camera_rust_out "${CMAKE_CURRENT_BINARY_DIR}/cargo")
set(camera_rust_archive "${camera_rust_out}/release/libdmon_camera_host.a")
add_custom_command(OUTPUT "${camera_rust_archive}"
    COMMAND "${CARGO_EXECUTABLE}" build --offline --locked --release
        --manifest-path "${camera_rust_manifest}" --target-dir "${camera_rust_out}"
    DEPENDS rust/Cargo.toml rust/Cargo.lock rust/src/lib.rs
    VERBATIM)
add_custom_target(build_camera_rust DEPENDS "${camera_rust_archive}")
add_library(dmon-camera-rust STATIC IMPORTED)
set_target_properties(dmon-camera-rust PROPERTIES IMPORTED_LOCATION "${camera_rust_archive}")
add_dependencies(dmon-camera-rust build_camera_rust)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
add_library(dmon-camera-core STATIC camera.cpp processing.cpp integrations.cpp v4l2controls.cpp)
target_link_libraries(dmon-camera-core PUBLIC Qt6::Widgets Qt6::Multimedia Qt6::Concurrent ZXing::ZXing)
add_library(dmon-camera-ui STATIC window.cpp gallery.cpp playback.cpp ui.cpp)
target_link_libraries(dmon-camera-ui PUBLIC dmon-camera-core Qt6::MultimediaWidgets dmon-camera-rust)
set(camera_entry "${CMAKE_CURRENT_BINARY_DIR}/camera-entry.o")
add_custom_command(OUTPUT "${camera_entry}"
    COMMAND "${RUSTC_EXECUTABLE}" --edition=2024 --crate-type=lib --emit=obj -O
        -o "${camera_entry}" "${CMAKE_CURRENT_SOURCE_DIR}/rust/src/entry.rs"
    DEPENDS rust/src/entry.rs VERBATIM)
set_source_files_properties("${camera_entry}" PROPERTIES GENERATED TRUE EXTERNAL_OBJECT TRUE)
qt_add_executable(dmon-camera qt_host.cpp "${camera_entry}")
target_link_libraries(dmon-camera PRIVATE dmon-camera-ui)
set_source_files_properties("../../assets/brand/svg/dmon-mark-small.svg" PROPERTIES QT_RESOURCE_ALIAS dmon-mark-small.svg)
set_source_files_properties("../../assets/brand/svg/dmon-mark-small-light.svg" PROPERTIES QT_RESOURCE_ALIAS dmon-mark-small-light.svg)
set_source_files_properties(assets/icons/dmon-camera-256.png PROPERTIES QT_RESOURCE_ALIAS camera-icon.png)
qt_add_resources(dmon-camera identity PREFIX "/" FILES assets/icons/dmon-camera-256.png
    "../../assets/brand/svg/dmon-mark-small.svg" "../../assets/brand/svg/dmon-mark-small-light.svg")
target_compile_definitions(dmon-camera PRIVATE DMON_CAMERA_VERSION="${PROJECT_VERSION}")
install(TARGETS dmon-camera RUNTIME DESTINATION ${CMAKE_INSTALL_BINDIR})
install(FILES org.dmon.Camera.desktop DESTINATION ${CMAKE_INSTALL_DATADIR}/applications)
foreach(size IN ITEMS 64 256)
    install(FILES assets/icons/dmon-camera-${size}.png
        DESTINATION ${CMAKE_INSTALL_DATADIR}/icons/hicolor/${size}x${size}/apps
        RENAME org.dmon.Camera.png)
endforeach()

if(BUILD_TESTING)
    find_package(Qt6 REQUIRED COMPONENTS Test)
    qt_add_executable(dmon-camera-tests tests.cpp)
    target_link_libraries(dmon-camera-tests PRIVATE dmon-camera-ui Qt6::Test)
    qt_add_resources(dmon-camera-tests test_identity PREFIX "/" FILES assets/icons/dmon-camera-256.png
        "../../assets/brand/svg/dmon-mark-small.svg" "../../assets/brand/svg/dmon-mark-small-light.svg")
    add_test(NAME camera-tests COMMAND dmon-camera-tests)
    add_test(NAME rust-presentation COMMAND "${CARGO_EXECUTABLE}" test --offline --locked
        --manifest-path "${camera_rust_manifest}" --target-dir "${camera_rust_out}")
    set_tests_properties(camera-tests PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen")
endif()
