//! CLI handler for `ce xray` (zero-config graph architecture X-Ray & invariant discovery).

use std::path::Path;
use std::process::ExitCode;

use ce_analysis::AnalysisService;
use ce_analysis::xray::{DiscoveredGateSpec, XrayOptions, format_xray_markdown};
use ce_server::resolve_workspace;
use ce_storage::GraphStore;

use crate::cli::XrayOutputFormat;

fn render_gate_yaml(spec: &DiscoveredGateSpec) -> String {
    let baseline_file = format!("baselines/{}.json", spec.id);
    format!(
        "id: {id}\n\
         category: Architectural\n\
         platform: agnostic\n\
         scope: Module\n\
         dimension: {dim}\n\
         name: {name:?}\n\
         severity: Error\n\
         description: {desc:?}\n\
         remediation: {rem:?}\n\
         target: {target:?}\n\
         message: {msg:?}\n\
         thresholds:\n  \
           warning: 1\n  \
           error: 1\n\
         query: |\n{indented_query}\n\
         ratchet:\n  \
           enabled: true\n  \
           baseline: {baseline_file}\n",
        id = spec.id,
        dim = spec.dimension,
        name = spec.name,
        desc = spec.description,
        rem = spec.remediation,
        target = spec.target,
        msg = spec.message,
        indented_query = spec
            .query
            .lines()
            .map(|l| format!("  {l}"))
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn cmd_xray(
    path: Option<&Path>,
    dir: Option<&Path>,
    db: Option<&Path>,
    project: Option<&str>,
    limit: usize,
    format: XrayOutputFormat,
    emit_gates: bool,
) -> Result<ExitCode, String> {
    let target_dir = path.or(dir);
    let paths = resolve_workspace(db, target_dir)?;
    let store = GraphStore::open_read_only(&paths.db_path)
        .map_err(|e| format!("Failed to open graph.db at {}: {e}", paths.db_path.display()))?;

    let svc = AnalysisService::new(&store);
    let opts = XrayOptions {
        limit_per_section: limit.max(1),
        project_filter: project.map(ToOwned::to_owned),
    };
    let report = svc
        .run_xray(&opts)
        .map_err(|e| format!("X-Ray analysis failed: {e}"))?;

    if emit_gates {
        let gates = report.discovered_gates();
        let ce_dir = ce_storage::resolve_ce_data_dir(&paths.root);
        let out_dir = ce_dir.join("gates").join("discovered");
        std::fs::create_dir_all(&out_dir)
            .map_err(|e| format!("Failed to create {}: {e}", out_dir.display()))?;
        let mut written = 0usize;
        for spec in &gates {
            let fname = format!("{}.yaml", spec.id.to_ascii_lowercase());
            let dest = out_dir.join(fname);
            let yaml = render_gate_yaml(spec);
            std::fs::write(&dest, yaml)
                .map_err(|e| format!("Failed to write {}: {e}", dest.display()))?;
            written += 1;
        }
        eprintln!(
            "Emitted {written} discovered SIG gate(s) to {} (run `ce gate ratchet --update` to lock baselines).",
            out_dir.display()
        );
    }

    match format {
        XrayOutputFormat::Text | XrayOutputFormat::Markdown => {
            crate::human_fmt::write_stdout_safe(&format_xray_markdown(&report))?;
        }
        XrayOutputFormat::Json => {
            let s = serde_json::to_string_pretty(&report)
                .map_err(|e| format!("JSON serialization error: {e}"))?;
            crate::human_fmt::write_stdout_safe(&s)?;
        }
        XrayOutputFormat::Yaml => {
            let s = serde_yaml::to_string(&report)
                .map_err(|e| format!("YAML serialization error: {e}"))?;
            crate::human_fmt::write_stdout_safe(&s)?;
        }
    }

    Ok(ExitCode::SUCCESS)
}
