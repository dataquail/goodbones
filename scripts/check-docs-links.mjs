// Fails when the built docs site has an internal link to a page, file or heading that is not
// there, or when a docs URL written in `crates/` or `schema/` leads nowhere: `goodbones init` and
// `infer` write some into users' manifests, and an editor shows the schemas'. Run at the end of
// the website's build.
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import * as path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const dist = path.join(root, "website/dist");
const origin = "https://dataquail.github.io";
const base = "/goodbones/";

const filesIn = (folder, keep) =>
  readdirSync(folder, { recursive: true, withFileTypes: true })
    .filter((one) => one.isFile() && keep(one.name))
    .map((one) => path.join(one.parentPath, one.name));

/** The built file a site path is served from, or null. */
const servedBy = (pathname) => {
  const at = path.join(dist, decodeURIComponent(pathname.slice(base.length)));
  const file = existsSync(at) && statSync(at).isDirectory() ? path.join(at, "index.html") : at;
  return existsSync(file) ? file : null;
};

const text = new Map();
const read = (file) => {
  if (!text.has(file)) text.set(file, readFileSync(file, "utf8"));
  return text.get(file);
};

/** Why a URL of the site leads nowhere, or null. A redirect is followed. */
const broken = (url) => {
  const file = url.pathname.startsWith(base) ? servedBy(url.pathname) : null;
  if (file === null) return "no such page";
  if (!file.endsWith(".html")) return null;
  const moved = /http-equiv="refresh" content="\d+;url=([^"]+)"/.exec(read(file));
  if (moved !== null) return broken(new URL(moved[1], url));
  const id = decodeURIComponent(url.hash.slice(1));
  return id === "" || read(file).includes(` id="${id}"`) ? null : "no such heading";
};

const problems = [];
const check = (from, href, page) => {
  const url = new URL(href, page);
  if (url.origin !== origin) return;
  const why = broken(url);
  if (why !== null) problems.push(`${path.relative(root, from)}: ${href} (${why})`);
};

let links = 0;
for (const file of filesIn(dist, (name) => name.endsWith(".html"))) {
  const page = new URL(base + path.relative(dist, file).replace(/index\.html$/, ""), origin);
  for (const [, href] of read(file).matchAll(/<a\b[^>]*?\shref="([^"]*)"/g)) {
    links += 1;
    check(file, href.replaceAll("&amp;", "&"), page);
  }
}

let printed = 0;
const sources = [
  ...filesIn(path.join(root, "schema"), (name) => name.endsWith(".json")),
  ...filesIn(path.join(root, "crates"), (name) => name.endsWith(".rs")),
];
for (const file of sources) {
  // A path with a `{…}` in it is a template, not a URL.
  for (const [url] of read(file).matchAll(
    /https:\/\/dataquail\.github\.io\/goodbones\/[\w/.#{-]*/g,
  )) {
    if (url.includes("{")) continue;
    printed += 1;
    check(file, url.replace(/\.$/, ""), origin);
  }
}

if (links === 0 || printed === 0) problems.push("nothing was checked: is the site built?");
if (problems.length > 0) {
  console.error(`${problems.length} broken docs links:\n  ${problems.join("\n  ")}`);
  process.exit(1);
}
console.log(`docs links: ${links} on the site and ${printed} in crates/ and schema/, all good`);
