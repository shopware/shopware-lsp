const assert = require('node:assert/strict');
const {test} = require('node:test');
const {runOrderRows} = require('../dist/runOrder.js');

test('numbers the entries of every chain and marks the own ones', () => {
  const rows = runOrderRows([
    {
      kind: 'tag',
      name: 'shopware.cart.processor',
      title: 'Services tagged shopware.cart.processor',
      entries: [
        {
          className: 'Shopware\\Core\\ProductCartProcessor',
          origin: 'Shopware',
          priority: 5000,
          fileUri: 'file:///product.php',
          line: 12,
        },
        {
          className: 'Acme\\Fee',
          origin: 'AcmeShop',
          priority: 0,
          own: true,
          orderUncertain: true,
          wraps: ['Acme\\OldFee'],
          registeredUri: 'file:///services.xml',
          registeredLine: 4,
        },
      ],
    },
    {
      kind: 'event',
      name: 'cart.loaded',
      title: 'Listeners of cart.loaded',
      entries: [
        {className: 'Listener', method: 'run', origin: 'Acme', priority: 0, prioritySource: 'X::Y'},
      ],
      inactive: [
        {className: 'Acme\\Lost', method: 'run', origin: 'AcmeShop', own: true, priority: 3, reason: 'No service.'},
      ],
    },
  ]);
  assert.deepEqual(rows.map(row => [row.label, row.description, row.detail]), [
    ['Services tagged shopware.cart.processor', undefined, undefined],
    ['1. ProductCartProcessor', 'Shopware · priority 5000', undefined],
    ['$(star-full) 2. Fee', 'AcmeShop · priority 0 · order among equals assumed', 'Decorates OldFee'],
    ['Listeners of cart.loaded', undefined, undefined],
    ['1. Listener::run()', 'Acme · priority X::Y, counted as 0', undefined],
    ['Never runs', undefined, undefined],
    ['$(star-full) Lost::run()', 'AcmeShop · priority 3', 'No service.'],
  ]);
  assert.deepEqual(rows[1].source, {uri: 'file:///product.php', line: 12});
  assert.deepEqual(rows[2].registration, {uri: 'file:///services.xml', line: 4});
  assert.equal(rows[2].source, undefined);
  assert.ok(rows[0].heading);
});
