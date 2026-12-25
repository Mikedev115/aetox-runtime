// The Window a jsdom package is installed through.
//
// The installer (dom.mjs) gives a file's page to whatever library exports
// `Window`, and jsdom's constructor is `JSDOM` — this is the wrapper that
// comment names. It is written beside the driver on every run, with the
// library's own entry in the import below, so a jsdom found in any of the
// places DOMLibrary looks is the one that gets loaded.
//
// A jsdom window is the global object of its own vm realm, so it owns every
// ECMAScript intrinsic — Object, Array, Promise, undefined — besides the page's
// names. The installer puts a window's own names on the host's global object,
// so the rule for which ones is vitest's own (its jsdom environment's
// `populateGlobal`, vitest 4.1.12): a name the host already has stays the
// host's, unless it is one of the page's interfaces — and the language never
// moves at all.
//
// The second rule is not cosmetic. jsdom's `Performance.prototype.now` reads
// the *global* `performance`, so a page's copy installed over the host's
// recurses until the stack ends; the same shape would break any library whose
// implementation reaches a host facility by its global name.
import * as jsdom from "__AETOX_JSDOM_ENTRY__"

const JSDOM = jsdom.JSDOM || (jsdom.default && jsdom.default.JSDOM)
if (typeof JSDOM !== "function") {
  throw new Error("the jsdom package exports no JSDOM")
}

// The language, not the page: the intrinsics every realm has its own copy of,
// which the host's global object already carries and must keep.
const HOST = new Set([
  "globalThis", "Infinity", "NaN", "undefined",
  "eval", "isFinite", "isNaN", "parseFloat", "parseInt",
  "decodeURI", "decodeURIComponent", "encodeURI", "encodeURIComponent",
  "escape", "unescape",
  "Object", "Function", "Boolean", "Symbol",
  "Error", "AggregateError", "EvalError", "RangeError", "ReferenceError",
  "SyntaxError", "TypeError", "URIError",
  "Number", "BigInt", "Math", "Date", "String", "RegExp",
  "Array", "Int8Array", "Uint8Array", "Uint8ClampedArray", "Int16Array",
  "Uint16Array", "Int32Array", "Uint32Array", "Float32Array", "Float64Array",
  "BigInt64Array", "BigUint64Array",
  "Map", "Set", "WeakMap", "WeakSet",
  "ArrayBuffer", "SharedArrayBuffer", "DataView", "Atomics", "JSON",
  "WeakRef", "FinalizationRegistry", "Promise", "Reflect", "Proxy",
  "Intl", "WebAssembly",
])

// What a page owns even when the host has a copy: vitest's KEYS, which are
// jsdom's own interface list plus the window names a test reaches for. A page's
// Event must be the one jsdom's dispatchEvent accepts, a page's Blob the one its
// FileReader reads — the host's copies are different realms' classes and fail
// the identity check the test is written against.
const PAGE = new Set([
  "DOMException", "EventTarget", "NamedNodeMap", "Node", "Attr", "Element", "DocumentFragment",
  "DOMImplementation", "Document", "XMLDocument", "CharacterData", "Text", "CDATASection",
  "ProcessingInstruction", "Comment", "DocumentType", "NodeList", "RadioNodeList",
  "HTMLCollection", "HTMLOptionsCollection", "DOMStringMap", "DOMTokenList", "StyleSheetList",
  "HTMLElement", "HTMLHeadElement", "HTMLTitleElement", "HTMLBaseElement", "HTMLLinkElement",
  "HTMLMetaElement", "HTMLStyleElement", "HTMLBodyElement", "HTMLHeadingElement",
  "HTMLParagraphElement", "HTMLHRElement", "HTMLPreElement", "HTMLUListElement",
  "HTMLOListElement", "HTMLLIElement", "HTMLMenuElement", "HTMLDListElement", "HTMLDivElement",
  "HTMLAnchorElement", "HTMLAreaElement", "HTMLBRElement", "HTMLButtonElement",
  "HTMLCanvasElement", "HTMLDataElement", "HTMLDataListElement", "HTMLDetailsElement",
  "HTMLDialogElement", "HTMLDirectoryElement", "HTMLFieldSetElement", "HTMLFontElement",
  "HTMLFormElement", "HTMLHtmlElement", "HTMLImageElement", "HTMLInputElement",
  "HTMLLabelElement", "HTMLLegendElement", "HTMLMapElement", "HTMLMarqueeElement",
  "HTMLMediaElement", "HTMLMeterElement", "HTMLModElement", "HTMLOptGroupElement",
  "HTMLOptionElement", "HTMLOutputElement", "HTMLPictureElement", "HTMLProgressElement",
  "HTMLQuoteElement", "HTMLScriptElement", "HTMLSelectElement", "HTMLSlotElement",
  "HTMLSourceElement", "HTMLSpanElement", "HTMLTableCaptionElement", "HTMLTableCellElement",
  "HTMLTableColElement", "HTMLTableElement", "HTMLTimeElement", "HTMLTableRowElement",
  "HTMLTableSectionElement", "HTMLTemplateElement", "HTMLTextAreaElement", "HTMLUnknownElement",
  "HTMLFrameElement", "HTMLFrameSetElement", "HTMLIFrameElement", "HTMLEmbedElement",
  "HTMLObjectElement", "HTMLParamElement", "HTMLVideoElement", "HTMLAudioElement",
  "HTMLTrackElement", "HTMLFormControlsCollection", "SVGElement", "SVGGraphicsElement",
  "SVGSVGElement", "SVGTitleElement", "SVGAnimatedString", "SVGNumber", "SVGStringList", "Event",
  "CloseEvent", "CustomEvent", "MessageEvent", "ErrorEvent", "HashChangeEvent", "PopStateEvent",
  "StorageEvent", "ProgressEvent", "PageTransitionEvent", "SubmitEvent", "UIEvent", "FocusEvent",
  "InputEvent", "MouseEvent", "KeyboardEvent", "TouchEvent", "CompositionEvent", "WheelEvent",
  "BarProp", "External", "Location", "History", "Screen", "Crypto", "Performance", "Navigator",
  "PluginArray", "MimeTypeArray", "Plugin", "MimeType", "FileReader", "FormData", "Blob", "File",
  "FileList", "ValidityState", "DOMParser", "XMLSerializer", "XMLHttpRequestEventTarget",
  "XMLHttpRequestUpload", "XMLHttpRequest", "WebSocket", "NodeFilter", "NodeIterator",
  "TreeWalker", "AbstractRange", "Range", "StaticRange", "Selection", "Storage",
  "CustomElementRegistry", "ShadowRoot", "MutationObserver", "MutationRecord",
  "DOMRectReadOnly", "DOMRect", "Image", "Audio", "Option", "CSS",
  // The window's own verbs. Most are own properties of jsdom's window and come
  // through the loop above; the event-target three are inherited, and a test
  // calls window.addEventListener directly.
  "addEventListener", "alert", "blur", "cancelAnimationFrame", "close", "confirm",
  "createPopup", "dispatchEvent", "document", "focus", "frames", "getComputedStyle",
  "history", "innerHeight", "innerWidth", "length", "location", "matchMedia",
  "moveBy", "moveTo", "name", "navigator", "open", "outerHeight", "outerWidth",
  "pageXOffset", "pageYOffset", "parent", "postMessage", "print", "prompt",
  "removeEventListener", "requestAnimationFrame", "resizeBy", "resizeTo", "screen",
  "screenLeft", "screenTop", "screenX", "screenY", "scroll", "scrollBy", "scrollLeft",
  "scrollTo", "scrollTop", "scrollX", "scrollY", "self", "stop", "top", "Window", "window",
])

// jsdom's addEventListener takes only a signal of its own realm, and the page
// has the host's AbortController, whose signals `fetch` takes. So a host signal
// is given to jsdom as one of jsdom's that aborts with it; vitest does the same.
function takeHostSignals(win) {
  const proto = win.EventTarget.prototype
  const listen = proto.addEventListener
  const twins = new WeakMap()
  const twin = (signal) => {
    let c = twins.get(signal)
    if (!c) {
      c = new win.AbortController()
      twins.set(signal, c)
      if (signal.aborted) c.abort(signal.reason)
      else signal.addEventListener("abort", () => c.abort(signal.reason), { once: true })
    }
    return c.signal
  }
  proto.addEventListener = function addEventListener(type, callback, options) {
    const signal = options !== null && typeof options === "object" ? options.signal : undefined
    if (signal instanceof AbortSignal && !(signal instanceof win.AbortSignal)) {
      return listen.call(this, type, callback, { ...options, signal: twin(signal) })
    }
    return listen.call(this, type, callback, options)
  }
}

// The options are the ones vitest's jsdom environment builds its window with
// (vitest/dist/chunks, `name: "jsdom"`), so a test that ran there sees the same
// document: the same URL, a visual window (requestAnimationFrame), and a
// window whose scripts and eval run.
export class Window {
  constructor(options = {}) {
    const dom = new JSDOM("<!DOCTYPE html>", {
      url: options.url || "http://localhost:3000",
      pretendToBeVisual: true,
      runScripts: "dangerously",
    })
    const win = dom.window
    takeHostSignals(win)
    const page = {}
    for (const name of Object.getOwnPropertyNames(win)) {
      if (HOST.has(name)) continue
      if (name in globalThis && !PAGE.has(name)) continue
      Object.defineProperty(page, name, {
        get() { return win[name] },
        set(v) { win[name] = v },
        enumerable: false,
        configurable: true,
      })
    }
    // The event-target methods are inherited from the window's prototype, and
    // vitest's window keys install them anyway: a test calls
    // `window.addEventListener` directly. They are bound, because the
    // installer's global is the host object, not the jsdom window.
    for (const name of PAGE) {
      if (Object.prototype.hasOwnProperty.call(page, name) || !(name in win)) continue
      const value = win[name]
      if (typeof value === "function") {
        Object.defineProperty(page, name, {
          value: value.bind(win),
          enumerable: false,
          configurable: true,
        })
        continue
      }
      Object.defineProperty(page, name, {
        get() { return win[name] },
        set(v) { win[name] = v },
        enumerable: false,
        configurable: true,
      })
    }
    return page
  }
}
