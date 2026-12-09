// The four modules this change filled in — console, process, util, module —
// checked by kind rather than by count: a name that is missing answers
// `undefined`, and every one of these is a function, an object or a boolean in
// Node, so `typeof` is the line that catches a gap.
import consoleModule from "node:console";
import util from "node:util";
import moduleModule from "node:module";

const say = (k, v) => console.log(k + "=" + JSON.stringify(v));
const kinds = (obj, names) => names.map((n) => n + ":" + typeof obj[n]).join(" ");

// ---- console -------------------------------------------------------------
say(
  "console kinds",
  kinds(consoleModule, [
    "Console", "assert", "clear", "context", "count", "countReset", "createTask",
    "debug", "dir", "dirxml", "error", "group", "groupCollapsed", "groupEnd",
    "info", "log", "profile", "profileEnd", "table", "time", "timeEnd",
    "timeLog", "timeStamp", "trace", "warn",
  ])
);
say("console.log is the global one", consoleModule.log === console.log);
say("createTask.run", typeof consoleModule.createTask("t").run);

// ---- process -------------------------------------------------------------
say(
  "process kinds",
  kinds(process, [
    "_events", "_eventsCount", "_maxListeners", "_exiting", "_preload_modules",
    "_fatalException", "_getActiveHandles", "_getActiveRequests", "_tickCallback",
    "_startProfilerIdleNotifier", "_stopProfilerIdleNotifier", "_debugEnd",
    "_debugProcess", "_rawDebug", "_kill", "_linkedBinding", "binding", "dlopen",
    "execve", "abort", "reallyExit", "ref", "unref", "openStdin",
    "availableMemory", "constrainedMemory", "cpuUsage", "threadCpuUsage",
    "resourceUsage", "getActiveResourcesInfo", "getBuiltinModule",
    "hasUncaughtExceptionCaptureCallback", "setUncaughtExceptionCaptureCallback",
    "assert", "loadEnvFile", "debugPort", "domain", "moduleLoadList", "config",
    "allowedNodeEnvironmentFlags", "finalization", "execPath", "sourceMapsEnabled",
    "setSourceMapsEnabled",
  ])
);
say("getBuiltinModule fs", typeof process.getBuiltinModule("node:fs").readFileSync);
say("getBuiltinModule nope", process.getBuiltinModule("nope"));
say("allowedNodeEnvironmentFlags is a Set", process.allowedNodeEnvironmentFlags instanceof Set);
say("hasUncaughtExceptionCaptureCallback", process.hasUncaughtExceptionCaptureCallback());
say("getActiveResourcesInfo is an array", Array.isArray(process.getActiveResourcesInfo()));
say("getActiveHandles is an array", Array.isArray(process._getActiveHandles()));
say("cpuUsage shape", Object.keys(process.cpuUsage()).sort());
say("resourceUsage shape", Object.keys(process.resourceUsage()).sort());
say("execPath is a string", typeof process.execPath === "string" && process.execPath.length > 0);

// ---- util ----------------------------------------------------------------
say(
  "util kinds",
  kinds(util, [
    "MIMEParams", "MIMEType", "_errnoException", "_exceptionWithHostPort", "_extend",
    "debug", "diff", "getCallSite", "getCallSites", "getSystemErrorMap",
    "getSystemErrorMessage", "isBoolean", "isBuffer", "isDate", "isError",
    "isFunction", "isNull", "isNullOrUndefined", "isNumber", "isObject",
    "isPrimitive", "isRegExp", "isString", "isSymbol", "isUndefined", "log",
    "parseEnv", "setTraceSigInt", "transferableAbortController",
    "transferableAbortSignal",
  ])
);
say("util predicates", [
  util.isBoolean(true),
  util.isDate(new Date(0)),
  util.isError(new Error("x")),
  util.isFunction(() => 1),
  util.isNull(null),
  util.isNullOrUndefined(undefined),
  util.isNumber(1),
  util.isObject({}),
  util.isPrimitive(1),
  util.isPrimitive({}),
  util.isRegExp(/x/),
  util.isString("x"),
  util.isSymbol(Symbol("x")),
  util.isUndefined(undefined),
]);
say("parseEnv", util.parseEnv("A=1\nB='two words'\n# c\nexport C=\"x\\ny\"\nD=v # tail"));
say("MIMEType essence", String(new util.MIMEType("text/html; charset=UTF-8")));
say("MIMEType params", new util.MIMEType("text/html; charset=UTF-8").params.get("charset"));
say("diff", util.diff("a\nb\nc", "a\nx\nc"));
say("diff equal", util.diff("same", "same"));
say("errno name", util.getSystemErrorMessage(-4092));
say("getSystemErrorName", [util.getSystemErrorName(-4092), util.getSystemErrorName(-2)]);
say("getSystemErrorName out of range", (() => {
  try {
    util.getSystemErrorName(2);
    return "no throw";
  } catch (e) {
    return e.name + ":" + e.code;
  }
})());
say("errno map size", util.getSystemErrorMap().size);
say("errno exception", (() => {
  const e = util._errnoException(-4092, "open", "x");
  return [e.code, e.errno, e.syscall];
})());
say("errno exception unknown code", (() => {
  const e = util._errnoException(-2, "open", "x");
  return [e.code, e.errno, e.syscall];
})());
say("exception with host port", (() => {
  const e = util._exceptionWithHostPort(-4092, "connect", "1.2.3.4", 80);
  return [e.code, e.address, e.port];
})());
say("_extend", util._extend({ a: 1 }, { b: 2 }));
say("transferableAbortSignal", (() => {
  const ac = new AbortController();
  return util.transferableAbortSignal(ac.signal) === ac.signal;
})());
say("transferableAbortController", typeof util.transferableAbortController().abort);

// `getCallSites` numbers the caller's own frame first, which is the contract.
function frame() {
  return util.getCallSites(1)[0].functionName;
}
say("getCallSites functionName", frame());

// ---- module --------------------------------------------------------------
say(
  "module kinds",
  kinds(moduleModule, [
    "_cache", "_debug", "_extensions", "_findPath", "_initPaths", "_load",
    "_nodeModulePaths", "_pathCache", "_preloadModules", "_resolveFilename",
    "_resolveLookupPaths", "constants", "enableCompileCache", "findPackageJSON",
    "flushCompileCache", "getCompileCacheDir", "getSourceMapsSupport",
    "globalPaths", "register", "registerHooks", "runMain", "setSourceMapsSupport",
    "stripTypeScriptTypes",
  ])
);
say("compileCacheStatus", moduleModule.constants.compileCacheStatus);
say("sourceMapsSupport", moduleModule.getSourceMapsSupport());
say("_nodeModulePaths", moduleModule._nodeModulePaths(process.cwd()).length > 0);
say("_resolveLookupPaths relative", moduleModule._resolveLookupPaths("./x", null));
say("_resolveFilename", typeof moduleModule._resolveFilename("node:fs", null));
say("_findPath of a builtin", moduleModule._findPath("node:fs", []));
say("isBuiltin new names", [
  moduleModule.isBuiltin("punycode"),
  moduleModule.isBuiltin("domain"),
  moduleModule.isBuiltin("constants"),
  moduleModule.isBuiltin("assert/strict"),
]);
say("enableCompileCache status is a status", [0, 1, 2, 3].includes(moduleModule.enableCompileCache().status));
