console.log("a");
Promise.reject(new Error("nobody catches me"));
Promise.resolve().then(() => { throw new Error("thrown in then"); });
setTimeout(() => console.log("timer ran"), 50);
