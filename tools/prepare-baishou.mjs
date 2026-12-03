import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { execFileSync } from 'node:child_process';

const root = process.cwd();
const backend = path.resolve(process.argv.includes('--backend') ? process.argv[process.argv.indexOf('--backend') + 1] : (process.env.BAISHOU_BACKEND || 'D:/baishou-memory-backend'));
if (!fs.existsSync(path.join(backend, 'runtime/dist/index.cjs'))) throw new Error(`backend unavailable: ${backend}`);
const lockPath = path.join(root, 'tools/baishou.lock.json');
const stage = path.join(root, 'src-tauri/resources/baishou');
const commit = 'aca7c89fd5cfa87457df7a4a18d83514d63bc8ba';
if (execFileSync('git', ['-C', backend, 'rev-parse', 'HEAD'], { encoding: 'utf8' }).trim() !== commit || execFileSync('git', ['-C', backend, 'status', '--porcelain', '--untracked-files=no'], { encoding: 'utf8' }).trim()) throw new Error('backend tracked source must match clean pinned commit');
const sha = p => crypto.createHash('sha256').update(fs.readFileSync(p)).digest('hex');
const files = (dir) => fs.readdirSync(dir, { withFileTypes: true }).sort((a,b) => a.name.localeCompare(b.name, 'en')).flatMap(d => { const p = path.join(dir,d.name); if (d.isSymbolicLink()) throw new Error(`Unexpected link: ${p}`); return d.isDirectory() ? (d.name === 'node_modules' ? [] : files(p)) : [p]; });
const modules = new Map();
function findPackage(name, from) {
  let dir = from;
  while (dir.startsWith(backend)) {
    const candidate = path.join(dir, 'node_modules', name);
    if (fs.existsSync(path.join(candidate, 'package.json'))) return candidate;
    const parent = path.dirname(dir); if (parent === dir) break; dir = parent;
  }
}
function visit(name, from, optional = false) {
  const p = findPackage(name, from);
  if (!p) { if (optional) return; throw new Error(`Missing dependency ${name} from ${from}`); }
  if (modules.has(p)) return;
  const pkg = JSON.parse(fs.readFileSync(path.join(p,'package.json'), 'utf8'));
  if (pkg.os && (pkg.os.includes('!win32') || (!pkg.os.includes('win32') && !pkg.os.every(x=>x.startsWith('!'))))) return;
  if (pkg.cpu && (pkg.cpu.includes('!x64') || (!pkg.cpu.includes('x64') && !pkg.cpu.every(x=>x.startsWith('!'))))) return;
  modules.set(p, pkg);
  for (const dep of Object.keys(pkg.dependencies || {})) visit(dep, p);
  for (const dep of Object.keys(pkg.optionalDependencies || {})) visit(dep, p, true);
}
for (const n of ['better-sqlite3','sqlite-vec','@libsql/client','@libsql/core','@libsql/hrana-client','libsql','@neon-rs/load','@huggingface/transformers']) visit(n, backend);
const input = [path.join(backend,'runtime/dist/index.cjs'), path.join(backend,'runtime/dist/index.cjs.map'), path.join(backend,'runtime/embed-server.cjs'), ...files(path.join(backend,'runtime/embed-model')), ...files(path.join(backend,'runtime/resources/database/drizzle')), ...[...modules.keys()].flatMap(files)];
const node = path.join(root,'src-tauri/resources/agent-sdk/node.exe');
if (!fs.existsSync(node)) throw new Error('Prepare Agent SDK Node first');
const hashes = Object.fromEntries(input.map(p=>[path.relative(backend,p).replaceAll('\\','/'),sha(p)]));
const fingerprint = crypto.createHash('sha256').update(JSON.stringify(hashes)).digest('hex');
const critical = Object.fromEntries(input.filter(p => p.startsWith(path.join(backend,'runtime') + path.sep)).map(p => [path.relative(backend,p).replaceAll('\\','/'), sha(p)]));
const data = { commit, nodeSha256: sha(node), critical, fingerprint, files: input.length, packages: [...modules.values()].map(p=>`${p.name}@${p.version}`).sort() };
if (process.argv.includes('--write-lock')) { fs.writeFileSync(lockPath, JSON.stringify(data,null,2)+'\n'); console.log(data); process.exit(0); }
const expected = JSON.parse(fs.readFileSync(lockPath,'utf8'));
if (JSON.stringify(data) !== JSON.stringify(expected)) throw new Error('Backend assets or Node differ from pinned lock');
for (const f of ['embed-guard.cjs','backend-preload.cjs']) if (!fs.existsSync(path.join(root,'src-tauri/baishou-runtime/support',f))) throw new Error(`Missing baishou-runtime support script: ${f}`);
fs.rmSync(stage,{recursive:true,force:true});
const runtime = path.join(stage,'runtime');
for (const p of input) { const rel = path.relative(backend,p); const dest = rel.startsWith(`runtime${path.sep}`) ? path.join(stage,rel) : path.join(runtime,rel); fs.mkdirSync(path.dirname(dest),{recursive:true}); fs.copyFileSync(p,dest); }
const support = path.join(root,'src-tauri/baishou-runtime');
if (!fs.existsSync(support)) throw new Error('Missing baishou-runtime support scripts');
fs.cpSync(support,runtime,{recursive:true});
const legal = path.join(stage,'legal'); fs.mkdirSync(legal,{recursive:true});
execFileSync('git',['-C',backend,'archive','--format=tar','-o',path.join(legal,'baishou-corresponding-source.tar'),commit]);
const agpl = fs.readFileSync(path.join(backend, 'vendor/baishou/LICENSE'), 'utf8');
const baishouNotice = fs.readFileSync(path.join(root, 'tools/baishou-legal.txt'), 'utf8');
fs.writeFileSync(path.join(legal, 'LICENSE-AGPL-3.0.txt'), agpl);
fs.writeFileSync(path.join(legal, 'README.txt'), baishouNotice);
fs.writeFileSync(path.join(legal, 'INSTALLER-LICENSE.txt'),
  `${baishouNotice.trim()}\n\nThe license, notices and corresponding-source archive are installed under resources/baishou/legal.\n\n${agpl}`);
const supplements = new Map(JSON.parse(fs.readFileSync(path.join(root, 'tools/baishou-license-sources.json'), 'utf8'))
  .flatMap(license => license.packages.map(pkg => [pkg, license])));
function packageLicense(dir, pkg) {
  const id = `${pkg.name}@${pkg.version}`;
  const names = fs.readdirSync(dir).filter(name => /^(licen[sc]e|notice|copyright)([.\-_]|$)/i.test(name) && fs.statSync(path.join(dir, name)).isFile());
  if (id === 'data-uri-to-buffer@4.0.1') names.push('README.md'); // The package includes its MIT text here.
  if (names.length) return names.map(name => `\n${name}\n${fs.readFileSync(path.join(dir, name), 'utf8')}\n`).join('');
  const license = supplements.get(id);
  if (!license) return '';
  const text = license.sourceFiles
    ? license.sourceFiles.map(file => fs.readFileSync(path.join(root, 'tools/baishou-licenses', file), 'utf8')).join('\n\n')
    : license.text;
  return `\n${license.file}\n${license.url}\n${text}\n`;
}
let notices = '\n\nBAISHOU RUNTIME DEPENDENCIES\n';
for (const [p,pkg] of modules) {
  notices += `\n${pkg.name}@${pkg.version} — ${typeof pkg.license === 'string' ? pkg.license : 'see license file'}\n`;
  notices += packageLicense(p, pkg) || 'NO LICENSE TEXT FOUND IN PACKAGE; REVIEW REQUIRED.\n';
}
fs.writeFileSync(path.join(legal,'RUNTIME-DEPENDENCY-NOTICES.txt'),notices);
// The upstream Drizzle source maps collapse paths to node_modules/src. Match
// the embedded source contents byte-for-byte against the installed maps.
const map = JSON.parse(fs.readFileSync(path.join(backend,'runtime/dist/index.cjs.map'),'utf8'));
const drizzle = findPackage('drizzle-orm', backend);
const drizzleContents = new Set(files(drizzle).filter(file => file.endsWith('.map'))
  .flatMap(file => JSON.parse(fs.readFileSync(file, 'utf8')).sourcesContent ?? []));
const bundleNames = new Set();
const unknown = [];
let drizzleCount = 0;
for (const [index, source] of map.sources.entries()) {
  const match = source.match(/node_modules\/(@[^/]+\/[^/]+|[^/]+)/);
  if (!match) continue;
  if (match[1] !== 'src') bundleNames.add(match[1]);
  else if (map.sourcesContent[index] && drizzleContents.has(map.sourcesContent[index])) {
    bundleNames.add('drizzle-orm');
    drizzleCount++;
  } else unknown.push(source);
}
let bundleNotices = `Packages identified in the pinned esbuild source map. ${drizzleCount} collapsed paths match the original Drizzle source maps.\n`;
const missing = [];
for (const name of [...bundleNames].sort()) {
  const p = findPackage(name,backend);
  if (!p) { missing.push(`${name}: package metadata missing`); continue; }
  const pkg = JSON.parse(fs.readFileSync(path.join(p,'package.json'),'utf8'));
  bundleNotices += `\n${pkg.name}@${pkg.version} — ${typeof pkg.license === 'string' ? pkg.license : 'license not identified'}\n`;
  const license = packageLicense(p, pkg);
  if (license) bundleNotices += license;
  else missing.push(`${pkg.name}@${pkg.version}: license text missing`);
  if (name === '@ai-sdk/provider-utils') {
    const readme = 'src/to-json-schema/zod3-to-json-schema/README.md';
    bundleNotices += `\nVendored zod3-to-json-schema — ${readme}\n${fs.readFileSync(path.join(p, readme), 'utf8')}\n`;
  }
}
bundleNotices += `\nUNRESOLVED LICENSE ATTRIBUTION:\n${missing.join('\n') || '(none)'}\n\nUnattributed source-map paths (${unknown.length}):\n${unknown.join('\n')}\n`;
fs.writeFileSync(path.join(legal,'BUNDLED-DEPENDENCY-NOTICES.txt'), bundleNotices);
console.log(`Prepared ${modules.size} packages and ${input.length} locked files in ${stage}`);
