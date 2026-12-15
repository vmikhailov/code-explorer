//! C/C++ project manifest parsers (`cmake`, `vcxproj`, `meson`, `vcpkg`, `conan`) — pure UAST output, zero `std::fs`.

pub mod cmake;
pub mod conan;
pub mod meson;
pub mod vcpkg;
pub mod vcxproj;
