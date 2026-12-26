// Makes one file of the page, which is then a part of the program. Written as a script, because each system's shell quotes in another way.
import { build } from "esbuild";
import { copyFileSync } from "node:fs";

await build({
  entryPoints: ["src/main.tsx"],
  outfile: "../crates/rowcomb-serve/page/app.js",
  bundle: true,
  minify: true,
  target: "es2022",
  jsx: "automatic",
  jsxImportSource: "preact",
  banner: { js: "/* Built from page/src. Contains Preact, Copyright (c) 2015-present Jason Miller, under the MIT License. */" },
  logLevel: "warning",
});
// Whoever passes Rowcomb on has to pass this on as well.
copyFileSync("node_modules/preact/LICENSE", "../crates/rowcomb-serve/page/preact.license.txt");
