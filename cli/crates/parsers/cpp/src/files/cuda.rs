//! Pure UAST CUDA C++ file parser (`.cu`, `.cuh`) — zero `std::fs`.
//!
//! Normalizes CUDA-specific qualifiers (`__global__`, `__device__`, `__host__`,
//! `__shared__`, `__constant__`, `__managed__`, `__noinline__`, `__forceinline__`,
//! `__launch_bounds__(...)`, `__restrict__`) and kernel launch triple-chevrons
//! (`<<<grid, block, ...>>>`) to spaces of identical byte length before delegating to
//! `tree-sitter-cpp` (`super::cpp::uast::parse_cpp_to_uast`), preserving exact UTF-8 byte
//! offsets into `ctx.source`.

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, is_test_file_path};
use ce_uast::{NodeId, UastArena};

pub const ID: ParserId = ParserId("cuda");

#[derive(Debug, Default, Clone, Copy)]
pub struct CudaParser;

impl FileParser for CudaParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["cu", "cuh"]
    }

    #[inline]
    fn is_callable_language(&self) -> bool {
        true
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with("_test.cu")
            || lower.ends_with("_test.cuh")
            || lower.ends_with("test.cu")
            || is_test_file_path(rel_path)
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let normalized = normalize_cuda_preserving_offsets(ctx.source);
        super::cpp::uast::parse_cpp_to_uast(&normalized)
    }
}

const CUDA_QUALIFIERS: &[&str] = &[
    "__global__",
    "__device__",
    "__host__",
    "__shared__",
    "__constant__",
    "__managed__",
    "__noinline__",
    "__forceinline__",
    "__restrict__",
    "__grid_constant__",
];

/// Replaces CUDA qualifiers and `<<<...>>>` launch syntax with ASCII spaces of the exact same
/// byte length (preserving newlines, comments, and string literals) so every `SourceSlice`
/// emitted by `tree-sitter-cpp` remains an exact byte index into the original `source`.
pub(crate) fn normalize_cuda_preserving_offsets(source: &str) -> String {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut out = bytes.to_vec();
    let mut i = 0usize;

    while i < len {
        // Line comment `// ...`
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Block comment `/* ... */`
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i < len {
                if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    i += 2;
                    break;
                }
                i += 1;
            }
            continue;
        }
        // String / char literals
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let q = bytes[i];
            i += 1;
            while i < len {
                if bytes[i] == b'\\' {
                    i += 1 + source[i + 1..].chars().next().map_or(0, char::len_utf8);
                    continue;
                }
                let ch = bytes[i];
                i += 1;
                if ch == q {
                    break;
                }
            }
            continue;
        }

        // Triple-chevron kernel launch `<<< ... >>>`
        if bytes[i] == b'<' && bytes.get(i + 1) == Some(&b'<') && bytes.get(i + 2) == Some(&b'<') {
            let launch_start = i;
            i += 3;
            let mut paren = 0usize;
            while i < len {
                if bytes[i] == b'(' {
                    paren += 1;
                } else if bytes[i] == b')' {
                    paren = paren.saturating_sub(1);
                } else if paren == 0
                    && bytes[i] == b'>'
                    && bytes.get(i + 1) == Some(&b'>')
                    && bytes.get(i + 2) == Some(&b'>')
                {
                    i += 3;
                    break;
                }
                i += 1;
            }
            blank_preserving_newlines(&mut out[launch_start..i]);
            continue;
        }

        // Identifier / CUDA qualifier check at word boundaries
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let ident = &source[start..i];
            if ident == "__launch_bounds__" {
                let mut j = i;
                while j < len && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if bytes.get(j) == Some(&b'(') {
                    let mut p = 1usize;
                    j += 1;
                    while j < len && p > 0 {
                        if bytes[j] == b'(' {
                            p += 1;
                        } else if bytes[j] == b')' {
                            p -= 1;
                        }
                        j += 1;
                    }
                    i = j;
                }
                blank_preserving_newlines(&mut out[start..i]);
            } else if CUDA_QUALIFIERS.contains(&ident) {
                blank_preserving_newlines(&mut out[start..i]);
            }
            continue;
        }

        i += 1;
    }

    String::from_utf8(out).unwrap_or_else(|_| source.to_owned())
}

fn blank_preserving_newlines(slice: &mut [u8]) {
    for b in slice {
        if *b != b'\n' && *b != b'\r' {
            *b = b' ';
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ce_uast::NodePayload;

    #[test]
    fn parses_cuda_kernels_device_helpers_includes_and_triple_chevron_launches() {
        let src = r#"
#include <cuda_runtime.h>

__device__ __forceinline__ float square_val(float x) {
    return x * x;
}

__global__ __launch_bounds__(256, 2) void vec_square(const float* __restrict__ in_buf, float* out_buf, int n) {
    __shared__ float tile[256];
    int idx = threadIdx.x;
    if (idx < n) {
        tile[idx] = square_val(in_buf[idx]);
        out_buf[idx] = tile[idx];
    }
}

void launch_kernel(const float* d_in, float* d_out, int n) {
    vec_square<<<(n + 255) / 256, 256>>>(d_in, d_out, n);
}
"#;
        let norm = normalize_cuda_preserving_offsets(src);
        assert_eq!(norm.len(), src.len(), "normalization must preserve byte length");

        let (arena, _) = CudaParser
            .parse_to_uast(&ParseContext::new("kernels/vec.cu", src))
            .expect("parse cuda");

        let imports: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::ImportDeclaration { source, .. } => Some(arena.slice_str(*source, src)),
                _ => None,
            })
            .collect();
        assert!(imports.contains(&"<cuda_runtime.h>"));

        let fns: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::FunctionDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert!(fns.contains(&"square_val"));
        assert!(fns.contains(&"vec_square"));
        assert!(fns.contains(&"launch_kernel"));

        let calls: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::CallExpression { method, .. } => Some(arena.slice_str(*method, src)),
                _ => None,
            })
            .collect();
        assert!(calls.contains(&"square_val"));
        assert!(calls.contains(&"vec_square"));
    }
}
