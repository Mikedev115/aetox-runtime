type Greeting = { who: string; n: number };

export function greet(g: Greeting): string {
  // สวัสดี — the app's comments are Thai, and a runtime that mishandles
  // non-ASCII source fails here first.
  return `${g.who} ${g.n}`;
}

const el = document.getElementById("app");
if (el) el.textContent = greet({ who: "aetox", n: 3 });
