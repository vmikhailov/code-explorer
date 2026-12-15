//! Scientific & Data project manifest parsers (`DESCRIPTION`, `Project.toml`, `fpm.toml`) —
//! pure UAST output, zero `std::fs`.

pub mod fpm;
pub mod julia_project;
pub mod r_description;
