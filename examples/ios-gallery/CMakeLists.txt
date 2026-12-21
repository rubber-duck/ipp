cmake_minimum_required(VERSION 3.24)
project(IPPGallery LANGUAGES OBJC)

get_filename_component(workspace "${CMAKE_CURRENT_SOURCE_DIR}/../.." ABSOLUTE)
set(IPP_BUNDLE_ID "org.ipp.gallery.metal" CACHE STRING "iOS gallery bundle identifier")
option(IPP_INSTRUMENTATION "Enable the separate Metal timing capture build" OFF)

if(CMAKE_OSX_SYSROOT MATCHES "[Ss]imulator")
    set(rust_target aarch64-apple-ios-sim)
else()
    set(rust_target aarch64-apple-ios)
endif()
if(IPP_INSTRUMENTATION)
    set(features --features instrumentation)
endif()

find_program(CARGO_EXECUTABLE cargo HINTS "$ENV{HOME}/.cargo/bin" REQUIRED)
set(archive "${CMAKE_BINARY_DIR}/cargo/${rust_target}/release/libipp_metal_host.a")
add_custom_target(MetalHost
    COMMAND "${CARGO_EXECUTABLE}" rustc --release --locked --target ${rust_target}
            --target-dir "${CMAKE_BINARY_DIR}/cargo" -p ipp-metal-host
            --lib --crate-type staticlib ${features}
    WORKING_DIRECTORY "${workspace}"
    BYPRODUCTS "${archive}" VERBATIM)

add_executable(IPPGallery MACOSX_BUNDLE main.m)
add_dependencies(IPPGallery MetalHost)
target_compile_options(IPPGallery PRIVATE -fobjc-arc)
target_link_libraries(IPPGallery PRIVATE "${archive}" "-framework UIKit" "-framework Foundation"
    "-framework QuartzCore" "-framework Metal" "-framework IOSurface" "-framework Security"
    "-framework CoreFoundation" "-framework CoreGraphics")
set_target_properties(IPPGallery PROPERTIES
    MACOSX_BUNDLE_INFO_PLIST "${CMAKE_CURRENT_SOURCE_DIR}/Info.plist.in"
    XCODE_ATTRIBUTE_PRODUCT_BUNDLE_IDENTIFIER "${IPP_BUNDLE_ID}"
    XCODE_ATTRIBUTE_TARGETED_DEVICE_FAMILY "1"
    XCODE_ATTRIBUTE_CODE_SIGN_STYLE "Automatic")

# Xcode copies these folders, including changed assets, before signing the bundle.
set(manifest "${workspace}/examples/demos/shared/native-assets.json")
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${manifest}")
file(READ "${manifest}" assets)
string(JSON prefix GET "${assets}" prefix)
set(mounts "    {\"${prefix}\", \".\"},\n")
foreach(group IN ITEMS common scenes)
    string(JSON count LENGTH "${assets}" ${group})
    math(EXPR last "${count} - 1")
    foreach(index RANGE ${last})
        if(group STREQUAL "scenes")
            string(JSON folder GET "${assets}" scenes ${index} directory)
            string(JSON prefix GET "${assets}" scenes ${index} prefix)
            string(APPEND mounts "    {\"${prefix}\", \"${folder}\"},\n")
        else()
            string(JSON folder GET "${assets}" common ${index})
        endif()
        list(APPEND products "${folder}")
    endforeach()
endforeach()
file(GENERATE OUTPUT "${CMAKE_CURRENT_BINARY_DIR}/gallery_sources.h"
    CONTENT "static const IPPIosReadSource gallerySources[] = {\n${mounts}};\n")
target_include_directories(IPPGallery PRIVATE "${workspace}/crates/ipp-metal-host/include" "${CMAKE_CURRENT_BINARY_DIR}")

foreach(folder IN LISTS products)
    set(asset "${workspace}/target/${folder}")
    if(NOT IS_DIRECTORY "${asset}")
        message(FATAL_ERROR "Build the gallery asset product first: ${folder}")
    endif()
    target_sources(IPPGallery PRIVATE "${asset}")
    set_source_files_properties("${asset}" PROPERTIES MACOSX_PACKAGE_LOCATION "Resources/GalleryAssets" XCODE_EXPLICIT_FILE_TYPE folder)
endforeach()
