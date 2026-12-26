#!/usr/bin/env node
/**
 * Deterministic Grader for Track A Coding Tasks (Tasks 1-3 on twentyhq/twenty).
 *
 * Evaluates an agent's completed edit in-place:
 *   1. TypeScript compilation (`tsgo --noEmit`)
 *   2. Held-out behavioral Jest suite (`acceptance-spec.template.ts`, 5 specs/task)
 *   3. CodeExplorer incremental scan + SIG-TWENTY-001..004 architectural gate check
 *   4. Exact API telemetry & prompt-cache USD cost from Antigravity transcript.jsonl
 *   5. Sandbox purity verification (no unauthorized reads outside repo or into .ce/)
 *   6. Optional `git reset --hard && git clean` after saving scorecard + git.diff
 *
 * Usage:
 *   node scripts/grade_coding_task.mjs \
 *     --repo /path/to/twenty --task t1 --arm ce --label t1-ce \
 *     --conv <conversation-id> --ce-bin ce --reset
 *   (Task-to-spec mapping in acceptance-spec.template.ts: t1 -> Feature 1, t2 -> Feature 3, t3 -> Feature 4)
 */
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const BENCH_ROOT = path.resolve(__dirname, '..');
const TEMPLATE_SPEC = path.join(__dirname, 'acceptance-spec.template.ts');
const MOUNTED_SPEC_REL = 'src/engine/core-modules/__bench14_acceptance__.spec.ts';
const APPDATA_BRAIN_DIR = path.join(os.homedir(), '.gemini', 'antigravity', 'brain');

function runCmd(command, args, cwd) {
  const res = spawnSync(command, args, {
    cwd,
    encoding: 'utf8',
    shell: false,
    maxBuffer: 32 * 1024 * 1024,
  });
  return {
    status: res.status ?? 1,
    stdout: res.stdout ?? '',
    stderr: res.stderr ?? '',
  };
}

function extractTelemetry(conversationId, repoDir, arm, pricing) {
  if (!conversationId) return null;
  const fullPath = path.join(APPDATA_BRAIN_DIR, conversationId, '.system_generated', 'logs', 'transcript_full.jsonl');
  const compactPath = path.join(APPDATA_BRAIN_DIR, conversationId, '.system_generated', 'logs', 'transcript.jsonl');
  const logPath = fs.existsSync(fullPath) ? fullPath : compactPath;
  if (!fs.existsSync(logPath)) return { error: `Transcript not found for ${conversationId}` };

  const repoNorm = repoDir.replace(/\\/g, '/').toLowerCase().replace(/\/+$/, '') + '/';
  const steps = fs.readFileSync(logPath, 'utf8').split(/\r?\n/).filter(Boolean).map((l) => JSON.parse(l));

  let firstTs = null;
  let lastTs = null;
  let llmTurns = 0;
  let totalToolCalls = 0;
  let uncachedIn = 0;
  let cachedIn = 0;
  let outTokens = 0;
  const toolBreakdown = {};
  const purityIssues = [];

  for (const s of steps) {
    if (s.created_at) {
      const t = Date.parse(s.created_at);
      if (!Number.isNaN(t)) {
        if (firstTs === null || t < firstTs) firstTs = t;
        if (lastTs === null || t > lastTs) lastTs = t;
      }
    }
    if (s.type === 'PLANNER_RESPONSE') {
      llmTurns += 1;
      uncachedIn += Number(s.input_tokens ?? 0);
      cachedIn += Number(s.cache_read_tokens ?? 0);
      outTokens += Number(s.output_tokens ?? 0);
      for (const tc of s.tool_calls ?? []) {
        totalToolCalls += 1;
        const name = tc.name ?? 'unknown';
        toolBreakdown[name] = (toolBreakdown[name] ?? 0) + 1;
        if (name === 'read_file' || name === 'edit_file' || name === 'write_file') {
          const p = String(tc.args?.Path ?? '').replace(/\\/g, '/').toLowerCase();
          if (!p.startsWith(repoNorm) || p.includes('/.ce/') || p.includes('/.codeexplorer/')) {
            purityIssues.push(`Step ${s.step_index}: unauthorized ${name} '${tc.args?.Path}'`);
          }
        }
        if (name === 'run_command') {
          const cmd = String(tc.args?.CommandLine ?? '').toLowerCase();
          if (arm === 'bare' && (cmd.includes('ce.exe') || cmd.includes('codebase-memory-mcp') || /\bce\s+(scan|context|query|gate|lineage|callers)\b/.test(cmd))) {
            purityIssues.push(`Step ${s.step_index}: bare arm invoked graph CLI`);
          }
          if (arm === 'cbm' && (cmd.includes('ce.exe') || /\bce\s+(scan|context|query|gate|lineage|callers)\b/.test(cmd))) {
            purityIssues.push(`Step ${s.step_index}: cbm arm invoked ce CLI`);
          }
          if (arm === 'ce' && cmd.includes('codebase-memory-mcp')) {
            purityIssues.push(`Step ${s.step_index}: ce arm invoked cbm CLI`);
          }
        }
      }
    }
  }

  const costUncachedOnly = ((uncachedIn + cachedIn) / 1e6) * pricing.inPerM + (outTokens / 1e6) * pricing.outPerM;
  const costWithCache = (uncachedIn / 1e6) * pricing.inPerM + (cachedIn / 1e6) * pricing.cacheReadPerM + (outTokens / 1e6) * pricing.outPerM;

  return {
    conversation_id: conversationId,
    wall_clock_seconds: firstTs !== null && lastTs !== null ? Number(((lastTs - firstTs) / 1000).toFixed(1)) : 0,
    llm_turns: llmTurns,
    total_tool_calls: totalToolCalls,
    tool_breakdown: toolBreakdown,
    api_uncached_input_tokens: uncachedIn,
    api_cache_read_tokens: cachedIn,
    api_total_input_tokens: uncachedIn + cachedIn,
    api_output_tokens: outTokens,
    cache_hit_ratio_pct: uncachedIn + cachedIn > 0 ? Number(((cachedIn / (uncachedIn + cachedIn)) * 100).toFixed(1)) : 0,
    pricing_usd_per_mtok: pricing,
    estimated_cost_usd_with_cache: Number(costWithCache.toFixed(4)),
    estimated_cost_usd_no_cache: Number(costUncachedOnly.toFixed(4)),
    purity_passed: purityIssues.length === 0,
    purity_issues: purityIssues,
  };
}

async function main() {
  const argv = process.argv.slice(2);
  let repoDir = '';
  let taskId = '';
  let featureNum = 0;
  let arm = 'ce';
  let saveLabel = '';
  let convId = '';
  let ceBin = process.env.CE_BIN || 'ce';
  let outRoot = path.join(BENCH_ROOT, 'results');
  let resetAfter = false;
  // Default Anthropic Opus pricing ($5/MTok uncached input, $0.50/MTok cache read, $25/MTok output)
  const pricing = { inPerM: 5.0, cacheReadPerM: 0.5, outPerM: 25.0 };

  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === '--repo') repoDir = path.resolve(argv[++i]);
    else if (argv[i] === '--task') taskId = argv[++i];
    else if (argv[i] === '--feature') featureNum = Number(argv[++i]);
    else if (argv[i] === '--arm') arm = argv[++i];
    else if (argv[i] === '--label') saveLabel = argv[++i];
    else if (argv[i] === '--conv') convId = argv[++i];
    else if (argv[i] === '--ce-bin') ceBin = argv[++i];
    else if (argv[i] === '--out-dir') outRoot = path.resolve(argv[++i]);
    else if (argv[i] === '--price-in') pricing.inPerM = Number(argv[++i]);
    else if (argv[i] === '--price-cache') pricing.cacheReadPerM = Number(argv[++i]);
    else if (argv[i] === '--price-out') pricing.outPerM = Number(argv[++i]);
    else if (argv[i] === '--reset') resetAfter = true;
  }

  // acceptance-spec.template.ts numbers: Feature 1 = t1 (api-key), Feature 3 = t2 (app-delete), Feature 4 = t3 (subdomain)
  const TASK_TO_SPEC_FEATURE = { t1: 1, t2: 3, t3: 4 };
  const SPEC_FEATURE_TO_TASK = { 1: 't1', 3: 't2', 4: 't3' };
  if (taskId && !featureNum) {
    featureNum = TASK_TO_SPEC_FEATURE[taskId] ?? 1;
  } else if (!taskId && featureNum) {
    taskId = SPEC_FEATURE_TO_TASK[featureNum] ?? `t${featureNum}`;
  } else if (!taskId && !featureNum) {
    taskId = 't1';
    featureNum = 1;
  }

  if (!repoDir || !fs.existsSync(repoDir)) {
    console.error('Provide valid --repo <path-to-twenty>');
    process.exit(1);
  }

  const serverDir = path.join(repoDir, 'packages', 'twenty-server');
  const mountedSpecAbs = path.join(serverDir, MOUNTED_SPEC_REL);

  runCmd('git', ['add', '-N', 'packages'], repoDir);
  const gitDiff = runCmd('git', ['diff', '--', 'packages'], repoDir).stdout;
  const tmpJson = path.join(os.tmpdir(), `bench14-jest-${Date.now()}.json`);

  // 1. TypeScript compile check (tsgo if present, else npx tsc; disable incremental cache for deterministic clean checks)
  const tsgoWin = path.join(repoDir, 'node_modules', '@typescript', 'native-preview-win32-x64', 'lib', 'tsgo.exe');
  const tsgoRes = fs.existsSync(tsgoWin)
    ? runCmd(tsgoWin, ['-p', 'tsconfig.json', '--declaration', 'false', '--incremental', 'false', '--noEmit'], serverDir)
    : runCmd('npx', ['tsc', '-p', 'tsconfig.json', '--incremental', 'false', '--noEmit'], serverDir);

  // 2. Held-out Jest behavioral specs
  let jestReport = null;
  try {
    fs.copyFileSync(TEMPLATE_SPEC, mountedSpecAbs);
    const jestArgs = [
      '--max-old-space-size=6144',
      path.join(repoDir, 'node_modules', 'jest', 'bin', 'jest.js'),
      '--runTestsByPath',
      MOUNTED_SPEC_REL,
      '--runInBand',
      '-t',
      `Feature ${featureNum}:`,
      '--json',
      `--outputFile=${tmpJson}`,
    ];
    runCmd(process.execPath, jestArgs, serverDir);
    if (fs.existsSync(tmpJson)) {
      jestReport = JSON.parse(fs.readFileSync(tmpJson, 'utf8'));
    }
  } finally {
    if (fs.existsSync(mountedSpecAbs)) fs.unlinkSync(mountedSpecAbs);
    if (fs.existsSync(tmpJson)) fs.unlinkSync(tmpJson);
  }

  // 3. Incremental scan + architectural gates via native ce CLI (ground-truth architectural grader)
  runCmd(ceBin, ['scan', repoDir, '--progress', 'quiet'], repoDir);
  const gateRes = runCmd(ceBin, ['gate', 'check', '-d', repoDir, '-f', 'json'], repoDir);
  let gateJson = null;
  try {
    gateJson = JSON.parse(gateRes.stdout);
  } catch {
    gateJson = { raw: (gateRes.stdout + '\n' + gateRes.stderr).slice(0, 2000) };
  }

  const allAssertions = jestReport?.testResults?.flatMap((tr) => tr.assertionResults ?? []) ?? [];
  const items = allAssertions.filter((a) => a.title.startsWith(`${featureNum}.`) && a.status !== 'pending');
  const passed = items.filter((a) => a.status === 'passed').length;
  const failures = items.filter((a) => a.status !== 'passed').map((a) => ({
    title: a.title,
    msg: (a.failureMessages?.[0] ?? '').split('\n').slice(0, 6).join('\n'),
  }));

  const newViolations = Number(gateJson?.new_violations ?? gateJson?.summary?.newViolations ?? (gateRes.status === 0 ? 0 : -1));
  const gatesPassed = Number(gateJson?.passed ?? gateJson?.summary?.passed ?? 0);
  const gatesFailed = Number(gateJson?.failed ?? gateJson?.summary?.failed ?? (gateRes.status === 0 ? 0 : 1));

  const telemetry = extractTelemetry(convId, repoDir, arm, pricing);
  const summary = {
    track: 'A-coding',
    label: saveLabel || `${taskId}-${arm}`,
    task: taskId,
    arm,
    feature: featureNum,
    compile_passed: tsgoRes.status === 0,
    compile_errors: tsgoRes.status === 0 ? '' : (tsgoRes.stdout + tsgoRes.stderr).slice(0, 800),
    behavioral_passed: passed,
    behavioral_total: items.length || 5,
    behavioral_failures: failures,
    gates_passed: gatesPassed,
    gates_failed: gatesFailed,
    new_sig_violations: newViolations,
    telemetry,
  };

  if (saveLabel) {
    const outDir = path.join(outRoot, saveLabel);
    fs.mkdirSync(outDir, { recursive: true });
    fs.writeFileSync(path.join(outDir, 'scorecard.json'), JSON.stringify(summary, null, 2));
    fs.writeFileSync(path.join(outDir, 'git.diff'), gitDiff);
    fs.writeFileSync(path.join(outDir, 'gates.json'), JSON.stringify(gateJson, null, 2));
  }

  console.log(JSON.stringify(summary, null, 2));

  if (resetAfter) {
    runCmd('git', ['reset', '--hard', 'HEAD'], repoDir);
    runCmd('git', ['clean', '-fd', '-e', '.ce', '-e', '.codeexplorer', '-e', 'node_modules', '-e', 'packages/*/node_modules', '-e', 'packages/*/dist'], repoDir);
    runCmd(ceBin, ['scan', repoDir, '--progress', 'quiet'], repoDir);
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
