import fs from "node:fs";
import path from "node:path";
import { execFileSync } from "node:child_process";

const sections = [
  "hino AI Chat — Third-party notices\n\nThis independently implemented application uses the components listed below. Each component retains its original license. No AAAAGENT source code, pet assets, voice models, or work system is included.\n",
];
const seen = new Set();
const supplements = JSON.parse(
  fs.readFileSync("licenses/upstream/index.json", "utf8"),
);
function include(name, version, license, directory, source = "") {
  const identity = `${name}@${version}`;
  if (seen.has(identity)) return;
  seen.add(identity);
  let files = [];
  try {
    files = fs
      .readdirSync(directory)
      .filter(
        (n) =>
          /^(licen[sc]e|notice|copyright)([.\-_]|$)/i.test(n) &&
          fs.statSync(path.join(directory, n)).isFile(),
      );
  } catch {}
  let texts = files
    .map((n) => `${n}\n${fs.readFileSync(path.join(directory, n), "utf8")}`)
    .join("\n\n");
  if (!texts && supplements[identity])
    texts = fs.readFileSync(
      path.join("licenses/upstream", supplements[identity]),
      "utf8",
    );
  if (!texts)
    throw new Error(
      `Missing license text for ${identity}; inspect upstream before distributing.`,
    );
  sections.push(
    `\n${"=".repeat(72)}\n${identity}\nLicense: ${license || "See upstream license"}\n${source}\n\n${texts || "License terms are identified by the SPDX expression above; consult the upstream project."}\n`,
  );
}
const lock = JSON.parse(fs.readFileSync("package-lock.json", "utf8"));
for (const [location, entry] of Object.entries(lock.packages)) {
  if (!location || entry.dev) continue;
  const directory = path.resolve(location);
  try {
    const pkg = JSON.parse(
      fs.readFileSync(path.join(directory, "package.json"), "utf8"),
    );
    include(
      pkg.name,
      pkg.version,
      pkg.license,
      directory,
      typeof pkg.repository === "string"
        ? pkg.repository
        : (pkg.repository?.url ?? ""),
    );
  } catch {}
}
const office = path.resolve("src-tauri/resources/office-reader");
if (fs.existsSync(path.join(office, "node_modules"))) {
  const officeLock = JSON.parse(
    fs.readFileSync(path.join(office, "package-lock.json"), "utf8"),
  );
  for (const location of Object.keys(officeLock.packages)) {
    if (!location) continue;
    const directory = path.join(office, location);
    const pkg = JSON.parse(
      fs.readFileSync(path.join(directory, "package.json"), "utf8"),
    );
    include(
      pkg.name,
      pkg.version,
      pkg.license,
      directory,
      typeof pkg.repository === "string"
        ? pkg.repository
        : (pkg.repository?.url ?? ""),
    );
  }
}
sections.push(
  `\n${"=".repeat(72)}\nWindows PDF runtime\nFull licenses are included under resources/pdf-runtime/notices.\n\n${fs.readFileSync("licenses/pdf-runtime/README.txt", "utf8")}`,
);
const metadata = JSON.parse(
  execFileSync(
    "cargo",
    [
      "metadata",
      "--manifest-path",
      "src-tauri/Cargo.toml",
      "--format-version",
      "1",
      "--filter-platform",
      "x86_64-pc-windows-msvc",
    ],
    { encoding: "utf8", maxBuffer: 16 * 1024 * 1024 },
  ),
);
for (const pkg of metadata.packages) {
  if (pkg.name === "hino-ai-chat") continue;
  include(
    pkg.name,
    pkg.version,
    pkg.license,
    path.dirname(pkg.manifest_path),
    `${pkg.repository ?? pkg.source ?? ""}\nUnmodified source: https://crates.io/api/v1/crates/${pkg.name}/${pkg.version}/download`,
  );
}
const baishouLegal = "src-tauri/resources/baishou/legal";
if (fs.existsSync(baishouLegal)) {
  for (const file of ["README.txt", "RUNTIME-DEPENDENCY-NOTICES.txt", "BUNDLED-DEPENDENCY-NOTICES.txt"]) {
    const source = path.join(baishouLegal, file);
    if (!fs.existsSync(source)) throw new Error(`Missing BaiShou notice: ${source}`);
    sections.push(`\n${"=".repeat(72)}\n${file}\n${fs.readFileSync(source, "utf8")}`);
  }
}
fs.mkdirSync("resources", { recursive: true });
fs.writeFileSync(
  "resources/THIRD_PARTY_NOTICES.txt",
  sections.join("\n"),
  "utf8",
);
console.log(`Third-party notices generated for ${seen.size} packages.`);
