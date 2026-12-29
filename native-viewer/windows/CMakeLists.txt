cmake_minimum_required(VERSION 3.20)

project(TailRemoteNativeWindowsViewer
    VERSION 0.1.0
    LANGUAGES CXX
)

if(NOT WIN32)
    message(FATAL_ERROR "TailRemoteNativeWindowsViewer is a Windows-only x64 prototype.")
endif()

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

option(TAILREMOTE_VIEWER_BUILD_TESTS "Build synthetic unit and integration tests" ON)

add_library(tailremote_viewer_core STATIC
    include/tailremote_viewer/transport_api.h
    src/bounded_queue.h
    src/media_clock.h
    src/metrics.h
    src/metrics.cpp
    src/pcm_converter.h
    src/pcm_converter.cpp
    src/audio_ring_buffer.h
    src/wasapi_audio_output.h
    src/wasapi_audio_output.cpp
    src/mf_h264_decoder.h
    src/mf_h264_decoder.cpp
    src/d3d11_renderer.h
    src/d3d11_renderer.cpp
    src/viewer_window.h
    src/viewer_window.cpp
    src/synthetic_generator.h
    src/synthetic_generator.cpp
    src/viewer_session.h
    src/viewer_session.cpp
)

target_include_directories(tailremote_viewer_core
    PUBLIC
        ${CMAKE_CURRENT_SOURCE_DIR}/include
    PRIVATE
        ${CMAKE_CURRENT_SOURCE_DIR}/src
)

target_compile_definitions(tailremote_viewer_core
    PUBLIC
        WIN32_LEAN_AND_MEAN
        NOMINMAX
        UNICODE
        _UNICODE
        _WIN32_WINNT=0x0A00
)

if(MSVC)
    target_compile_options(tailremote_viewer_core PUBLIC
        /W4
        /permissive-
        /Zc:__cplusplus
        /EHsc
        /utf-8
    )
endif()

target_link_libraries(tailremote_viewer_core
    PUBLIC
        d3d11
        dxgi
        mf
        mfplat
        mfuuid
        wmcodecdspuuid
        ole32
        uuid
        avrt
        user32
        gdi32
        winmm
)

add_executable(tailremote-native-viewer
    src/main.cpp
)

target_link_libraries(tailremote-native-viewer
    PRIVATE
        tailremote_viewer_core
)

target_include_directories(tailremote-native-viewer
    PRIVATE
        ${CMAKE_CURRENT_SOURCE_DIR}/src
)

if(TAILREMOTE_VIEWER_BUILD_TESTS)
    enable_testing()
    add_executable(tailremote-viewer-tests
        tests/viewer_tests.cpp
    )
    target_link_libraries(tailremote-viewer-tests
        PRIVATE
            tailremote_viewer_core
    )
    target_include_directories(tailremote-viewer-tests
        PRIVATE
            ${CMAKE_CURRENT_SOURCE_DIR}/src
    )
    add_test(NAME tailremote_viewer_unit_and_smoke_tests
        COMMAND tailremote-viewer-tests
    )
endif()
