const l=[];const p=x=>l.push(x);
Promise.resolve().then(()=>{p('p1');process.nextTick(()=>p('t-in-p'));Promise.resolve().then(()=>p('p2'))});process.nextTick(()=>{p('t1');Promise.resolve().then(()=>p('p-in-t'));process.nextTick(()=>p('t2'))});
setTimeout(()=>{p('timer');Promise.resolve().then(()=>p('tp'));process.nextTick(()=>p('tt'))},150);
require('fs').readFile(__filename,()=>{p('io');Promise.resolve().then(()=>p('ip'));process.nextTick(()=>p('it'))});
const {StringDecoder}=require('string_decoder');const d=new StringDecoder('utf8');const b=Buffer.from('กขค€😀');let s='';for(const x of b)s+=d.write(Buffer.from([x]));p(s+d.end());
process.on('exit',()=>console.log(l.join(' ')));
const c=require('child_process').spawn(process.execPath,['--version']);let o='';c.stdout.setEncoding('utf8').on('data',x=>o+=x);c.on('close',()=>console.log('all of it',o.length>3));
