const assert = require('node:assert/strict');
const {test} = require('node:test');
const {variableColors} = require('../dist/scssColorsModel.js');

test('leaves the colors that are written out to VS Code', () => {
  const colors = ['$primary', '#fff', 'rgb(0, 0, 0)', '$a_b'];
  assert.deepEqual(variableColors(colors, color => color), ['$primary', '$a_b']);
});
