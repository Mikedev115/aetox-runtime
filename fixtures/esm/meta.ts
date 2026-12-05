const url: string = import.meta.url;
const i = url.lastIndexOf('/');
console.log('esm meta: file=' + url.slice(i + 1));
