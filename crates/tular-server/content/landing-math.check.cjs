// Run: node crates/tular-server/content/landing-math.check.cjs
// Checks static/landing.js against the worked example in docs/CONTRACT.md section 5.
const assert = require("node:assert/strict");
const m = require("../static/landing.js");
const q = m.quote({ price: 499000, eb: 199000, codePct: 10, friendPct: 5 });
assert.equal(q.early, 300000);
assert.equal(q.code, 19900);
assert.equal(q.friend, 8955);
assert.equal(q.total, 170145);
// 499000 -> 199000 -> 179100 -> 170145
assert.equal(m.quote({ price: 499000, eb: 199000, codePct: 10, friendPct: 0 }).total, 179100);
// no slot left: normal price, code and friend still stack
assert.equal(m.quote({ price: 499000, eb: null, codePct: 10, friendPct: 5 }).total, 426645);
// early bird above the normal price never raises the price
assert.equal(m.quote({ price: 100000, eb: 150000, codePct: 0, friendPct: 0 }).total, 100000);
// commissions floor on amount paid: 170145 * 20% = 34029, * 5% = 8507
const c = m.commissions(170145, 20, 5, true, true);
assert.deepEqual(c, { l1: 34029, l2: 8507 });
assert.deepEqual(m.commissions(170145, 20, 5, false, false), { l1: 0, l2: 0 });
assert.deepEqual(m.commissions(170145, 20, 5, true, false), { l1: 34029, l2: 0 });
console.log("landing math ok");
