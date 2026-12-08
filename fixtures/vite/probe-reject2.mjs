process.on("unhandledRejection", (e) => console.log("caught UR:", e && e.message));
Promise.reject(new Error("ur2"));
setTimeout(() => console.log("timer ran"), 50);
