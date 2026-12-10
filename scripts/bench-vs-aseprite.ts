// Benchmark: native Rust `sprite-mcp` (over real MCP stdio JSON-RPC) vs Aseprite CLI (`aseprite -b`).
// Run with: node scripts/bench-vs-aseprite.ts

import { spawn, spawnSync, type ChildProcessWithoutNullStreams } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { performance } from 'node:perf_hooks';
import { createInterface, type Interface } from 'node:readline';
import walkCycle from '../crates/sprite-engine/tests/examples/walk_cycle_ops.json' with { type: 'json' };

const ROOT = resolve(import.meta.dirname, '..');
const MCP_BIN = process.env.SPRITE_MCP_BIN ?? join(ROOT, 'target/release/sprite-mcp');
const ASEPRITE_BIN = process.env.ASEPRITE ?? 'aseprite';

const ITERATIONS = Number(process.env.BENCH_ITERS ?? 5);

interface JsonRpcResponse {
  id?: number;
  result?: any;
  error?: { code: number; message: string };
}

class McpStdioClient {
  private proc: ChildProcessWithoutNullStreams;
  private rl: Interface;
  private nextId = 1;
  private pending = new Map<number, { resolve: (v: any) => void; reject: (e: Error) => void }>();

  constructor(dir: string, exportsDir: string) {
    this.proc = spawn(MCP_BIN, ['--dir', dir, '--exports', exportsDir], {
      stdio: ['pipe', 'pipe', 'pipe'],
    });
    this.rl = createInterface({ input: this.proc.stdout });
    this.rl.on('line', (line) => {
      if (!line.trim()) return;
      const msg = JSON.parse(line) as JsonRpcResponse;
      if (msg.id !== undefined) {
        const entry = this.pending.get(msg.id);
        if (entry) {
          this.pending.delete(msg.id);
          if (msg.error) entry.reject(new Error(`JSON-RPC ${msg.error.code}: ${msg.error.message}`));
          else entry.resolve(msg.result);
        }
      }
    });
    this.proc.on('exit', (code) => {
      for (const [, p] of this.pending) p.reject(new Error(`sprite-mcp exited (${code})`));
      this.pending.clear();
    });
  }

  request(method: string, params: unknown = {}): Promise<any> {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.proc.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id, method, params })}\n`);
    });
  }

  notify(method: string, params: unknown = {}): void {
    this.proc.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', method, params })}\n`);
  }

  async init(): Promise<void> {
    await this.request('initialize', {
      protocolVersion: '2025-06-18',
      capabilities: {},
      clientInfo: { name: 'bench', version: '1.0.0' },
    });
    this.notify('notifications/initialized');
  }

  async callTool(name: string, args: unknown = {}): Promise<any> {
    const res = await this.request('tools/call', { name, arguments: args });
    if (res?.isError) {
      throw new Error(`Tool ${name} error: ${JSON.stringify(res.content)}`);
    }
    return res;
  }

  async close(): Promise<void> {
    this.proc.stdin.end();
    await new Promise<void>((resolve) => {
      if (this.proc.exitCode !== null) return resolve();
      this.proc.once('exit', () => resolve());
    });
    this.rl.close();
  }
}

function extractSpriteId(res: any): string {
  const text = res.content.find((c: any) => c.type === 'text')?.text ?? '';
  const m = /spr_[A-Za-z0-9_-]{22}/.exec(text);
  if (!m) throw new Error(`Missing sprite_id in ${text}`);
  return m[0];
}

function runAseprite(args: string[]): void {
  const res = spawnSync(ASEPRITE_BIN, ['-b', ...args], { stdio: 'pipe' });
  if (res.status !== 0) {
    throw new Error(`aseprite failed (${res.status}): ${res.stderr.toString()}`);
  }
}

async function measure(fn: () => Promise<void> | void, iters = ITERATIONS): Promise<{ median: number; min: number; max: number }> {
  // 1 warmup run
  await fn();
  const times: number[] = [];
  for (let i = 0; i < iters; i++) {
    const t0 = performance.now();
    await fn();
    times.push(performance.now() - t0);
  }
  times.sort((a, b) => a - b);
  return {
    median: times[Math.floor(times.length / 2)],
    min: times[0],
    max: times[times.length - 1],
  };
}

function fmt(ms: number): string {
  return ms < 10 ? `${ms.toFixed(2)} ms` : `${ms.toFixed(1)} ms`;
}

async function buildLargeFixture(client: McpStdioClient, outPath: string): Promise<string> {
  const created = await client.callTool('create_sprite', {
    width: 128,
    height: 128,
    name: 'large128',
    palette: 'endesga-32',
  });
  const id = extractSpriteId(created);
  const ops: any[] = [
    { op: 'add_layer', name: 'bg' },
    { op: 'add_layer', name: 'fx' },
  ];
  // 16 frames total (frame 0 already exists -> add 15)
  for (let f = 0; f < 15; f++) ops.push({ op: 'add_frame' });
  const colors = ['#e43b44', '#feae34', '#63c74d', '#0095e9', '#b55088', '#ffffff'];
  for (let f = 0; f < 16; f++) {
    const c = colors[f % colors.length];
    const x = (f * 6) % 96;
    const y = (f * 5) % 96;
    ops.push({ op: 'gradient', target: { layer: 'bg', frame: f }, from: [0, 0], to: [127, 127], colors: ['#181425', '#3a4466'], dither: 'bayer4' });
    ops.push({ op: 'rect', target: { layer: 'Layer 1', frame: f }, from: [x, y], to: [x + 31, y + 31], color: c, filled: true });
    ops.push({ op: 'ellipse', target: { layer: 'fx', frame: f }, from: [x + 8, y + 8], to: [x + 27, y + 27], color: '#feae34', filled: false });
    ops.push({ op: 'outline', target: { layer: 'Layer 1', frame: f }, color: '#181425' });
  }
  ops.push({ op: 'add_tag', name: 'spin', from: 0, to: 15 });
  await client.callTool('apply_ops', { sprite_id: id, ops, label: 'build 128x128x16' });
  const exp = await client.callTool('export', { sprite_id: id, format: 'aseprite', filename: 'large128_fixture' });
  const link = exp.content.find((c: any) => c.type === 'resource_link');
  const exportedPath = (link.uri as string).replace(/^file:\/\//, '');
  // Copy exported fixture to outPath via fs
  const { copyFileSync } = await import('node:fs');
  copyFileSync(exportedPath, outPath);
  return id;
}

async function main() {
  if (!existsSync(MCP_BIN)) {
    throw new Error(`sprite-mcp binary not found at ${MCP_BIN}. Run: cargo build --release -p sprite-mcp`);
  }
  const aseVerRes = spawnSync(ASEPRITE_BIN, ['--version'], { encoding: 'utf8' });
  if (aseVerRes.error || aseVerRes.status !== 0) {
    throw new Error(`aseprite not found at ${ASEPRITE_BIN}. Put it on the PATH or set ASEPRITE.`);
  }
  const aseVer = aseVerRes.stdout.trim();
  const mcpVer = spawnSync(MCP_BIN, ['--version'], { encoding: 'utf8' }).stdout.trim();
  console.log(`Benchmarking ${mcpVer} (${MCP_BIN}) vs ${aseVer} (${ASEPRITE_BIN})`);
  console.log(`Iterations per test: ${ITERATIONS} (+ 1 warmup)\n`);

  const work = mkdtempSync(join(tmpdir(), 'sprite-bench-'));
  const mcpDir = join(work, 'mcp-sprites');
  const mcpExports = join(work, 'mcp-exports');
  const aseOut = join(work, 'ase-out');
  mkdirSync(mcpDir, { recursive: true });
  mkdirSync(mcpExports, { recursive: true });
  mkdirSync(aseOut, { recursive: true });

  const client = new McpStdioClient(mcpDir, mcpExports);
  await client.init();

  try {
    // Prepare 32x32 walk-cycle fixture
    const wcCreated = await client.callTool('create_sprite', walkCycle.create);
    const wcId = extractSpriteId(wcCreated);
    await client.callTool('apply_ops', { sprite_id: wcId, ops: walkCycle.ops, label: 'walk cycle' });
    const wcText = wcCreated.content.find((c: any) => c.type === 'text')?.text ?? '';
    const wcFileMatch = /^File:\s*(.+)$/m.exec(wcText);
    if (!wcFileMatch) throw new Error(`Missing File line in ${wcText}`);
    const wcAsePath = wcFileMatch[1].trim();

    // Prepare 128x128 16-frame 3-layer fixture
    const largeAsePath = join(work, 'large128.aseprite');
    const largeId = await buildLargeFixture(client, largeAsePath);

    const rows: { scenario: string; mcp: number; ase: number; note: string }[] = [];

    // 1a. 32x32x4 sheet export (warm in-session)
    const s1Warm = await measure(() =>
      client.callTool('export', { sprite_id: wcId, format: 'sheet', filename: 'wc_sheet', sheet: { layout: 'horizontal', json: 'hash' } }),
    );
    const s1Ase = await measure(() =>
      runAseprite([wcAsePath, '--sheet', join(aseOut, 'wc.png'), '--data', join(aseOut, 'wc.json'), '--format', 'json-hash', '--sheet-type', 'horizontal']),
    );
    rows.push({ scenario: '32x32 (4f) export sheet PNG+JSON [warm MCP]', mcp: s1Warm.median, ase: s1Ase.median, note: `min ${fmt(s1Warm.min)} vs ${fmt(s1Ase.min)}` });

    // 1b. 32x32x4 sheet export (cold spawn MCP + import + export)
    const s1Cold = await measure(async () => {
      const cdir = join(work, `cold-${Math.random().toString(36).slice(2)}`);
      const c = new McpStdioClient(cdir, join(cdir, 'exp'));
      await c.init();
      const imp = await c.callTool('import_file', { path: wcAsePath });
      const cid = extractSpriteId(imp);
      await c.callTool('export', { sprite_id: cid, format: 'sheet', filename: 'wc_cold', sheet: { layout: 'horizontal', json: 'hash' } });
      await c.close();
    });
    rows.push({ scenario: '32x32 (4f) cold spawn + import + export sheet', mcp: s1Cold.median, ase: s1Ase.median, note: `includes process spawn + JSON-RPC init` });

    // 2. 128x128x16 sheet export (warm in-session)
    const s2Warm = await measure(() =>
      client.callTool('export', { sprite_id: largeId, format: 'sheet', filename: 'large_sheet', sheet: { layout: 'horizontal', json: 'hash' } }),
    );
    const s2Ase = await measure(() =>
      runAseprite([largeAsePath, '--sheet', join(aseOut, 'large.png'), '--data', join(aseOut, 'large.json'), '--format', 'json-hash', '--sheet-type', 'horizontal']),
    );
    rows.push({ scenario: '128x128 (16f, 3L) export sheet PNG+JSON [warm]', mcp: s2Warm.median, ase: s2Ase.median, note: `min ${fmt(s2Warm.min)} vs ${fmt(s2Ase.min)}` });

    // 3. 128x128x16 GIF export
    const s3Warm = await measure(() =>
      client.callTool('export', { sprite_id: largeId, format: 'gif', filename: 'large_anim' }),
    );
    const s3Ase = await measure(() =>
      runAseprite([largeAsePath, '--save-as', join(aseOut, 'large.gif')]),
    );
    rows.push({ scenario: '128x128 (16f, 3L) export animated GIF [warm]', mcp: s3Warm.median, ase: s3Ase.median, note: `min ${fmt(s3Warm.min)} vs ${fmt(s3Ase.min)}` });

    // 4. 128x128x16 individual PNG frames
    const s4Warm = await measure(() =>
      client.callTool('export', { sprite_id: largeId, format: 'png', filename: 'large_frame' }),
    );
    const s4Ase = await measure(() =>
      runAseprite([largeAsePath, '--save-as', join(aseOut, 'large_frame_{frame}.png')]),
    );
    rows.push({ scenario: '128x128 (16f, 3L) export 16 PNG frames [warm]', mcp: s4Warm.median, ase: s4Ase.median, note: `min ${fmt(s4Warm.min)} vs ${fmt(s4Ase.min)}` });

    // 5. Iterative agent editing loop: 10 sequential draw + preview steps on a 32x32 sprite
    const iterCreated = await client.callTool('create_sprite', { width: 32, height: 32, name: 'iter_sprite', palette: 'pico-8' });
    const iterId = extractSpriteId(iterCreated);
    const iterAsePath = join(work, 'iter_ase.aseprite');
    const initLua = join(work, 'init.lua');
    writeFileSync(
      initLua,
      `local spr = Sprite(32, 32)\nspr:saveCopyAs("${iterAsePath.replace(/\\/g, '\\\\')}")\n`,
    );
    runAseprite(['--script', initLua]);

    const stepLua = join(work, 'step.lua');
    writeFileSync(
      stepLua,
      `local spr = app.activeSprite
local img = spr.cels[1].image
local c = Color{ r=255, g=204, b=170, a=255 }
for y = 4, 15 do
  for x = 4, 15 do
    img:drawPixel(x, y, c)
  end
end
spr:saveAs(spr.filename)
`,
    );

    const s5Mcp = await measure(async () => {
      for (let i = 0; i < 10; i++) {
        await client.callTool('apply_ops', {
          sprite_id: iterId,
          label: `step ${i}`,
          ops: [{ op: 'rect', target: { layer: 'Layer 1', frame: 0 }, from: [4 + (i % 8), 4], to: [15 + (i % 8), 15], color: '#ffccaa', filled: true }],
          preview: { scale: 4 },
        });
      }
    }, 3);

    const s5Ase = await measure(() => {
      for (let i = 0; i < 10; i++) {
        runAseprite([iterAsePath, '--script', stepLua, '--scale', '4', '--save-as', join(aseOut, `iter_${i}.png`)]);
      }
    }, 3);
    rows.push({ scenario: '10-step agent loop (draw + save + 4x PNG preview)', mcp: s5Mcp.median, ase: s5Ase.median, note: `${fmt(s5Mcp.median / 10)}/step vs ${fmt(s5Ase.median / 10)}/step` });

    // Print Markdown summary table
    console.log('| Scenario | `sprite-mcp` (median) | `aseprite -b` (median) | Speedup | Notes |');
    console.log('| --- | ---: | ---: | ---: | --- |');
    for (const r of rows) {
      const speedup = r.ase / r.mcp;
      console.log(`| ${r.scenario} | ${fmt(r.mcp)} | ${fmt(r.ase)} | **${speedup.toFixed(1)}x** | ${r.note} |`);
    }
  } finally {
    await client.close();
    rmSync(work, { recursive: true, force: true });
  }
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
