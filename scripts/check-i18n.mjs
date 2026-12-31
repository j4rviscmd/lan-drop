import { readdir, readFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import ts from "typescript";

const dir = fileURLToPath(new URL("../src/i18n/", import.meta.url));

// Why: catalogs are TypeScript modules; transpiling in memory and importing via a data: URL lets the check run under plain node without a build step or extra loader dependency.
async function load(file) {
  const source = await readFile(file, "utf8");
  const { outputText } = ts.transpileModule(source, {
    compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
  });
  return import(`data:text/javascript;base64,${Buffer.from(outputText).toString("base64")}`);
}

function flatten(value, prefix = "", out = new Map()) {
  for (const [k, v] of Object.entries(value)) {
    const key = prefix ? `${prefix}.${k}` : k;
    if (typeof v === "string") out.set(key, v);
    else if (v !== null && typeof v === "object") flatten(v, key, out);
  }
  return out;
}

function placeholders(text) {
  return [...text.matchAll(/\{\{(\w+)\}\}/g)].map((m) => m[1]).sort();
}

const errors = [];
const catalogs = new Map();
const files = (await readdir(dir)).filter((f) => /^[a-z]{2}\.ts$/.test(f)).sort();

for (const file of files) {
  const lang = file.slice(0, 2);
  const mod = await load(path.join(dir, file));
  const catalog = mod[lang];
  if (catalog === null || typeof catalog !== "object") {
    errors.push(`${file}: missing named export "${lang}"`);
    continue;
  }
  catalogs.set(lang, flatten(catalog));
}

const base = catalogs.get("en");
if (!base) {
  console.error("i18n check failed: src/i18n/en.ts with an en catalog is required");
  process.exit(1);
}
if (!catalogs.has("ja")) errors.push("src/i18n/ja.ts: missing catalog");

for (const [lang, catalog] of catalogs) {
  for (const key of base.keys()) {
    if (!catalog.has(key)) errors.push(`${lang}: missing key "${key}"`);
  }
  for (const [key, value] of catalog) {
    if (value.trim() === "") errors.push(`${lang}: empty translation for "${key}"`);
    if (!base.has(key)) {
      errors.push(`${lang}: extra key "${key}"`);
      continue;
    }
    const want = placeholders(base.get(key));
    const got = placeholders(value);
    if (want.join() !== got.join()) {
      errors.push(
        `${lang}: placeholder mismatch for "${key}" (en: [${want.join(", ")}], ${lang}: [${got.join(", ")}])`,
      );
    }
  }
}

const counts = [...catalogs].map(([lang, catalog]) => `${lang}=${catalog.size}`).join(" ");
if (errors.length > 0) {
  console.error(`i18n check failed (${counts}):`);
  for (const e of errors) console.error(`  - ${e}`);
  process.exit(1);
}
console.log(`i18n ok (${counts})`);
