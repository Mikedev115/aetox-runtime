const enc = btoa('hello');
console.log('api base64: btoa=' + enc);
console.log('api base64: btoa-len=' + enc.length);
console.log('api base64: atob=' + atob(enc));
console.log('api base64: roundtrip=' + (atob(btoa('a b\tc')) === 'a b\tc'));
console.log('api base64: utf8-buffer=' + Buffer.from('héllo').toString('base64'));
