# What a `.js` file means — Node's rule, read from the source, and the three decisions it forced

2026-12-09 · lane L of `docs/specs/2026-12-10-overnight-brief.md` §7.1 · branch `overnight/lane-L`
Base: `overnight/integration` @ `6f13ea7`

Every line below is either quoted from the v22.23.2 source (the Node on this machine,
`node --version` → `v22.23.2`), or measured against that binary with a probe whose file and
output are in `.aetox-rt/scratch/mt/` and `.aetox-rt/overnight/L/L0-node-probes.log`.
Nothing here is from memory.

---

## 1. There are two decision points, and they must agree

A module's type is decided twice in Node — once on the way in through `require()`, once on
the way in through `import` — by two different files:

| path | file | function |
|---|---|---|
| `require()` | `lib/internal/modules/cjs/loader.js` | `Module._extensions['.js']` |
| `import` / `import()` | `lib/internal/modules/esm/get_format.js` | `getFileProtocolModuleFormat` |

Both are in `nodejs/node` at tag **v22.23.2**:
<https://github.com/nodejs/node/blob/v22.23.2/lib/internal/modules/cjs/loader.js#L6411-L6457>
<https://github.com/nodejs/node/blob/v22.23.2/lib/internal/modules/esm/get_format.js#L130-L175>

The `require` side, verbatim (`loader.js`, `Module._extensions['.js']`):

```js
if (StringPrototypeEndsWith(filename, '.cjs')) {
    format = 'commonjs';
  } else if (StringPrototypeEndsWith(filename, '.mjs')) {
    format = 'module';
  } else if (StringPrototypeEndsWith(filename, '.js')) {
    pkg = packageJsonReader.getNearestParentPackageJSON(filename);
    const typeFromPjson = pkg?.data.type;
    if (typeFromPjson === 'module' || typeFromPjson === 'commonjs' || !typeFromPjson) {
      format = typeFromPjson;
    }
  }
```

The `import` side, verbatim (`get_format.js`, `getFileProtocolModuleFormat`):

```js
  if (ext === '.js') {
    const { type: packageType, pjsonPath, exists: foundPackageJson } = getPackageScopeConfig(url);
    if (packageType !== 'none') {
      return packageType;
    }

    // The controlling `package.json` file has no `type` field.
    switch (getOptionValue('--experimental-default-type')) {
      case 'module': { return underNodeModules(url) ? 'commonjs' : 'module'; }
      case 'commonjs': { return 'commonjs'; }
      default: {
        const format = detectModuleFormat(source, url);
        ...
        return format;
      }
    }
  }
```

So, the tree both sides agree on:

| extension | decision |
|---|---|
| `.mjs` | ES module, always |
| `.cjs` | CommonJS, always |
| `.js` | nearest package.json `"type"`: `"module"` → ESM, `"commonjs"` → CJS, **absent or anything else → syntax detection** |
| `.json` | JSON module (`formats.js` `extensionFormatMap['.json'] = 'json'`) |
| `.node` | native addon (`Module._extensions['.node']` → `process.dlopen`); the ESM loader only exposes it with `--experimental-addon-modules` |
| `.wasm` | wasm, `import` only |
| no extension | `getPackageType(url) === 'module'` → `getFormatOfExtensionlessFile` (wasm-magic sniff, else module); a non-`none` type → that type; otherwise detection |
| any other | `import` → `ERR_UNKNOWN_FILE_EXTENSION`; `require` → `findLongestRegisteredExtension` falls back to `'.js'`, so it loads as JavaScript |

`--experimental-default-type` is **not** the default behaviour. With no flag, the `default:`
branch runs, i.e. detection. `--experimental-default-type` only matters when the user passes it,
and it has one asymmetry worth naming: `module` does **not** apply under `node_modules`
(`underNodeModules(url) ? 'commonjs' : 'module'`).

## 2. The package scope: what is looked for, and where the search stops

`lib/internal/modules/package_json_reader.js` (v22.23.2), `findParentPackageJSON`:

```js
    if (StringPrototypeEndsWith(checkPath, path.sep + 'node_modules')) {
      return undefined;
    }
    const maybePackageJSONPath = checkPath + path.sep + 'package.json';
    const stat = internalFsBinding.internalModuleStat(checkPath + path.sep + 'package.json');
```

Three facts that matter and that aetox gets wrong today:

1. **The walk stops at a `node_modules` directory** and returns *undefined* — no package.json
   is found. It does not fall back to "therefore CommonJS"; it falls through to detection.
2. **No package.json at all** is `type: 'none'` (`deserializePackageJSON`'s
   `contents === undefined` branch), not "ESM".
3. **An unknown `"type"` value is not an error**: `deserializePackageJSON` says
   *"type: 'none', // Ignore unknown types for forwards compatibility"*, and the CJS handler
   above only accepts `'module'`/`'commonjs'`, so `"type": "banana"` → detection.
   Measured: probe **N5**, `ban/a.js` with `require('fs')` under `{"type":"banana"}` →
   `ban-cjs object`, exit 0.

## 3. Syntax detection — Node's own pseudo-code for it

`doc/api/modules.html` §"All together", the `require()` resolution algorithm, gives the exact
rule (`MAYBE_DETECT_AND_LOAD`) — <https://nodejs.org/docs/latest-v22.x/api/modules.html#all-together>:

```
1. If the source code of X can be parsed as a CommonJS module, load X as a CommonJS module. STOP.
2. Else, if the source code of X can be parsed as ECMAScript module using DETECT_MODULE_SYNTAX,
   a. Load X as an ECMAScript module. STOP.
3. THROW the SyntaxError from attempting to parse X as CommonJS in 1. STOP.
```

and the same page's `LOAD_AS_FILE`:

```
2. If X.js is a file,
   a. Find the closest package scope SCOPE to X.
   b. If no scope was found
      1. MAYBE_DETECT_AND_LOAD(X.js)
   c. If the SCOPE/package.json contains "type" field,
      1. If the "type" field is "module", load X.js as an ECMAScript module. STOP.
      2. If the "type" field is "commonjs", load X.js as a CommonJS module. STOP.
   d. MAYBE_DETECT_AND_LOAD(X.js)
```

What counts as module syntax is listed under *Syntax detection* in
`doc/api/packages.html` — <https://nodejs.org/docs/latest-v22.x/api/packages.html#syntax-detection>:
`import`/`export` statements, `import.meta`, top-level `await`, and **lexical redeclarations of
the CommonJS wrapper variables** (`require`, `module`, `exports`, `__dirname`, `__filename`);
`import()` alone does not force ESM.

Measured on this machine, same binary the suite runs against:
probe **N1** `.js` with `require`, no package.json → `cjs-ok function`, exit 0;
probe **N2** `.js` with `export`, no package.json → `esm-ok 42`, exit 0. Both, one directory.
That pair *is* detection: the same scope, two verdicts, decided by the file's own syntax.

## 4. `require()` of an ES module, in v22.23.2

`doc/api/modules.html` §"Loading ECMAScript modules using `require()`", version history:

> v23.0.0, v22.12.0, v20.19.0 — This feature is no longer behind the `--experimental-require-module` CLI flag.

and:

> The result returned by `require()` is the module namespace object, which places the default
> export in the `.default` property, similar to the results returned by `import()`.

`ERR_REQUIRE_ESM` still exists in the file but is unreachable by default — `loader.js` guards it:

```js
  if ((loadedFormat === 'module' || loadedFormat === 'module-typescript') &&
    !getOptionValue('--experimental-require-module')) {
    const err = getRequireESMError(module, pkg, source, filename);
    throw err;
  }
```

The one refusal that survives is a module graph with unsettled top-level await. Measured —
probe **N10**, `require('./tla.mjs')`:

```
tla-err ERR_REQUIRE_ASYNC_MODULE "require() cannot be used on an ESM graph with top-level await. Use import() instead. To see where the top-level await comes from, use --experimental-print-required-tla.\n  From D:\\…\\reqtla.js \n  Requiring D:\\…\\tla.mjs "
```

and probe **N11**, `require('./mod/e.js')` where `mod/package.json` is `{"type":"module"}`:

```
mod-esm 7
reqesm-ok 7 [ 'v' ]
```

— the namespace, keys `['v']` (no `default` when the module has no default export).

For the record, the per-extension form the "type" decision takes on this path: probe **N4**,
a `.js` with `require()` inside a `{"type":"module"}` scope, is a reference error at runtime,
not a module-type error:

```
ReferenceError: require is not defined in ES module scope, you can use import instead
This file is being treated as an ES module because it has a '.js' file extension and '…\package.json' contains "type": "module".
```

## 5. `import` of a CommonJS module: the named exports are *static*

`lib/internal/modules/esm/translators.js` (v22.23.2), CJS strategy:

```js
  const { exportNames, module } = cjsPreparseModuleExports(filename, source, sourceFormat);
  cjsCache.set(url, module);
  const namesWithDefault = exportNames.has('default') ?
    [...exportNames] : ['default', ...exportNames];
```

and `cjsPreparseModuleExports` calls `cjsParse(source || '')` — **cjs-module-lexer**, vendored at
`deps/cjs-module-lexer` — then walks `reexports` transitively:

```js
      if (format === 'commonjs' ||
        (!BuiltinModule.normalizeRequirableId(resolved) && findLongestRegisteredExtension(resolved) === '.js')) {
        const { exportNames: reexportNames } = cjsPreparseModuleExports(resolved, undefined, format);
```

Consequence: the export names are decided by the *text*, before the module runs, and the answer
is narrower than `Object.keys(module.exports)`. Measured, same pair of files:

| probe | CJS source | `import` result |
|---|---|---|
| N6 | `module.exports = { alpha: 1, beta: 2 }` | **fails**: `SyntaxError: Named export 'alpha' not found. The requested module './c.cjs' is a CommonJS module…` |
| N7 | `module.exports.alpha = 1; module.exports.beta = 2` | `named2 1 2`, exit 0 |

So `require-exports-shape` matters: `module.exports = {…}` is only reachable through `default`.

## 6. `exports` / `imports` / `main`

`doc/api/modules.html` §"All together" gives the conditions each side uses:

```
LOAD_PACKAGE_EXPORTS:  CONDITIONS = ["node", "require", "module-sync"]   (when require(esm) is on)
LOAD_PACKAGE_IMPORTS:  CONDITIONS = ["node", "require", "module-sync"]
```

and `doc/api/packages.html` §`"main"`: *"The `"exports"` field, if it exists, takes precedence
over the `"main"` field when importing the package by name."*

aetox does not implement this itself: `crate::resolve::bare` / `crate::resolve::imports` call
`oxc_resolver` through `rust/src/resolve.rs`, which implements the same algorithm. **Measured,
not assumed** — a 4-case side-by-side (exports map with `require`/`import` conditions,
`imports` map `#internal`, `main` fallback, a subpath that only `exports` allows) is
`.aetox-rt/overnight/L/L3-maps.log`, §L3. It did not change any code, which is why §7's
"decisions" do not include one about maps.

---

## The three decisions this forced

### D1 — An ambiguous `.js` is parsed as CommonJS, and only retried as ESM when that parse fails

Not "default to CommonJS" and not "default to ESM": Node runs
`MAYBE_DETECT_AND_LOAD` (§3), which is *try CJS, on a SyntaxError try ESM, otherwise report the
CJS error*. The verdict is per file, from the file's own text, and cached for the job.

Source: `doc/api/modules.html` §All together (`MAYBE_DETECT_AND_LOAD`, steps 1–3) +
`lib/internal/modules/esm/get_format.js#L145-L160` (`detectModuleFormat(source, url)`).

Consequence in aetox: `loader::format_of` can no longer answer `Esm | Cjs` from the path alone.
It answers `Esm | Cjs | Detect`, and the caller that has V8 in hand —
`module::load_one` and `module::cb_cjs_require` — resolves `Detect` by compiling the text.
Detection is what keeps the 3,059 from becoming "3,059 tests that now fail the other way":
aetox's own `.js` fixtures and the TS/Vite paths are ESM files with no `"type": "module"` in
reach, and Node loads them as ESM for exactly this reason.

### D2 — `node_modules` is a boundary of the package.json *search*, not a type

Today `format_of` stops the walk at `node_modules` and then answers **CommonJS** for anything
under it and **ESM** for anything outside it. Node stops the same walk at the same place
(`findParentPackageJSON`) and then answers **`none`**, which falls into detection — for files
outside `node_modules` *and* inside it. `underNodeModules` is used by Node for exactly two
things: the `MODULE_TYPELESS_PACKAGE_JSON` warning, and `--experimental-default-type=module`.
Neither is the default.

Source: `lib/internal/modules/package_json_reader.js#L113-L130` (`findParentPackageJSON`) and
`get_format.js` (the `underNodeModules(url) ? 'commonjs' : 'module'` line is inside
`case 'module':`, i.e. only under an explicit flag).

Consequence: the "no package.json → ESM (outside node_modules)" and "→ CJS (inside)" pair is
deleted; both go to detection. `loader::mark_esm` survives untouched and still wins: a file the
resolver reached through an import-side field (`exports` conditions, `module`) is ESM whatever
its text parses as. That is a deliberate deviation from Node's letter, kept because it is the
only thing holding up packages that ship ESM through `module` while declaring
`"type": "commonjs"` (fflate, html-encoding-sniffer, @testing-library/dom — the comment on
`mark_esm` names them), and because detection now agrees with it in every case where the file
really is ESM.

### D3 — `require()` of ESM answers the namespace; the only refusal is `ERR_REQUIRE_ASYNC_MODULE`

`ERR_REQUIRE_ESM` must not be thrown at all: in v22.23.2 it is behind
`!getOptionValue('--experimental-require-module')`, and that flag has been the default since
22.12.0 (§4). A pending top-level `await` is the one case that fails, and it fails with Node's
own code and message, not with a sentence of ours.

Source: `doc/api/modules.html` §Loading ECMAScript modules using `require()` (version history,
"no longer behind the flag") + `loader.js` `Module._extensions['.js']`'s
`getRequireESMError` guard + probe N10/N11 (§4).

Consequence: keep `module::require_esm`, drop its homemade message
(`"require() of … cannot complete: the module uses top-level await"`) for
`ERR_REQUIRE_ASYNC_MODULE` and Node's wording. Nothing else in the `require` path changes.

---

## What this note deliberately does not decide

- **The `MODULE_TYPELESS_PACKAGE_JSON` warning.** Node emits it when a `.js` in a scope whose
  package.json exists but has no `"type"` is detected as ESM (`get_format.js`
  `warnTypelessPackageJsonFile`). Not implemented: stderr is compared byte-for-byte by several
  gates, and the warning is advice, not behaviour. Listed as a risk, not as a rule.
- **`.ts` / `.mts` / `.cts` / `.tsx`.** Node's rules for these only exist under
  `--experimental-strip-types`, off by default in 22. aetox's own rules stay as they are.
- **`--experimental-default-type`.** Not implemented; aetox has no such flag, and its default
  (`detect`) is exactly what aetox now does.
