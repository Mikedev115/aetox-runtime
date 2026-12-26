import http from 'node:http';
const run=async(name,h,body)=>{const s=http.createServer((q,r)=>h(q,r).catch(e=>r.end('E'+e.message)));await new Promise(r=>s.listen(0,'127.0.0.1',r));const out=await Promise.race([fetch(`http://127.0.0.1:${s.address().port}`,{method:body?'POST':'GET',body}).then(r=>r.text()),new Promise(r=>setTimeout(()=>r('HANG'),1500))]);console.log(name,out)}
await run('iter',async(q,r)=>{let n=0;for await(const x of q)n+=x.length;r.end('n'+n)},'abc');
await run('iter-enc',async(q,r)=>{q.setEncoding('utf8');let n='';for await(const x of q)n+=x;r.end('n'+n)},'abc');
await run('iter-empty',async(q,r)=>{let n=0;for await(const x of q)n+=x.length;r.end('n'+n)});
await run('late',async(q,r)=>{await new Promise(r=>setTimeout(r,20));let n=0;for await(const x of q)n+=x.length;r.end('n'+n)},'abc');
await run('writes',async(q,r)=>{r.write('a');r.write(Buffer.from('b'));r.end('c')},'abc');
await run('writehead',async(q,r)=>{r.writeHead(200,{'content-type':'text/plain'});r.write('a');r.end('c')});
await run('pipe',async(q,r)=>{q.pipe(r)},'abc');
await run('pipeline',async(q,r)=>{const {pipeline}=await import('node:stream/promises');await pipeline(q,r)},'abc');
await run('blob',async(q,r)=>{const c=[];for await(const x of q)c.push(x);r.end(Buffer.concat(c))},new Blob(['xyz']));
process.exit(0)
