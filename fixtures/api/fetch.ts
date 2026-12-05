const res = await fetch('http://127.0.0.1:8787/hello.txt');
const body = await res.text();
console.log('api fetch: status=' + res.status);
console.log('api fetch: ok=' + res.ok);
console.log('api fetch: body=' + body.trim());
console.log('api fetch: content-type=' + (res.headers.get('content-type') === 'text/plain'));
const res2 = await fetch('http://127.0.0.1:8787/data.json');
console.log('api fetch: json=' + JSON.stringify(await res2.json()));
