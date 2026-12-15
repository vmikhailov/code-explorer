//! Python project manifest parsers (`pyproject.toml`, `requirements*.txt`, `setup.py`,
//! `setup.cfg`, `Pipfile`, Conda `environment.yml`) — pure UAST output, zero `std::fs`.

pub mod conda;
pub mod pyproject;
