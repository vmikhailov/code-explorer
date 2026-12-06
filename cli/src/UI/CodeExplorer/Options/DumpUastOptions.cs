using CommandLine;

namespace CodeExplorer.Options;

[Verb("dump-uast", Hidden = true, HelpText = "Dump canonical UAST JSONL for a manifest of source files.")]
public sealed class DumpUastOptions
{
    [Option("root", Required = true, HelpText = "Root directory containing the source files.")]
    public string Root { get; set; } = string.Empty;

    [Option("manifest", Required = true, HelpText = "Path to a newline-delimited manifest of relative file paths.")]
    public string Manifest { get; set; } = string.Empty;

    [Option("out", Required = true, HelpText = "Output JSONL file path.")]
    public string Output { get; set; } = string.Empty;
}
