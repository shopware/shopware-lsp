const assert = require('node:assert/strict');
const {test} = require('node:test');
const {withoutKnownDefinitions} = require('../dist/scssDefinitionModel.js');

const location = (uri, startLine, startCharacter, endLine, endCharacter) => ({
  uri: {toString: () => uri},
  range: {
    start: {line: startLine, character: startCharacter},
    end: {line: endLine, character: endCharacter},
  },
});

test('drops a definition another provider returns with a wider range', () => {
  const name = location('file:///a.scss', 2, 7, 2, 10);
  const other = location('file:///b.scss', 2, 7, 2, 10);
  const mixin = location('file:///a.scss', 2, 0, 4, 1);
  assert.deepEqual(withoutKnownDefinitions([name, other], [mixin]), [other]);
  assert.deepEqual(withoutKnownDefinitions([name], [name]), []);
});

test('keeps what the other provider does not have', () => {
  const name = location('file:///a.scss', 2, 7, 2, 10);
  assert.deepEqual(withoutKnownDefinitions([name], []), [name]);
  const starts = location('file:///a.scss', 2, 8, 4, 1);
  const ends = location('file:///a.scss', 1, 0, 2, 9);
  assert.deepEqual(withoutKnownDefinitions([name], [starts, ends]), [name]);
});
