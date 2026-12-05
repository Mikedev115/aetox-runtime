const mod = await import('./lib-math.ts');
console.log('esm dynamic: 4*5=' + mod.mul(4, 5));
