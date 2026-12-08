// `import "postcss"` from inside vite's dist, which is how vite loads the CSS
// processor. Run from the frontend directory: `node` resolves the "import"
// condition to postcss's ESM entry and this runtime must do the same, or the
// first .css file in a build stops at "Unexpected token 'export'".
try {
  const m = await import("postcss");
  const postcss = m.default ?? m;
  console.log("postcss loaded:", typeof postcss);
  const out = await postcss([]).process("a{color:red}", { from: undefined });
  console.log("processed:", out.css);
} catch (e) {
  console.log("THREW:", String(e && e.message).split("\n")[0]);
  console.log(String(e && e.stack).split("\n").slice(0, 8).join("\n"));
  process.exit(1);
}
