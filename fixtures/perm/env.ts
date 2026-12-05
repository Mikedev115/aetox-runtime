const v = process.env.AETOX_SECRET_TOKEN;
if (typeof v === 'string' && v.length === 0) throw new Error('unreachable');
