export interface PositionLike {
  line: number;
  character: number;
}

export interface LocationLike {
  uri: {toString(): string};
  range: {start: PositionLike; end: PositionLike};
}

/**
 * The definitions another provider does not have. VS Code's SCSS support finds
 * those in the open file and returns the whole `@mixin`, not only its name.
 * Two answers for one definition would open a list instead of jumping to it.
 */
export function withoutKnownDefinitions<T extends LocationLike>(
  definitions: T[],
  known: LocationLike[],
): T[] {
  return definitions.filter(definition => !known.some(other =>
    other.uri.toString() === definition.uri.toString()
    && !isBefore(definition.range.start, other.range.start)
    && !isBefore(other.range.end, definition.range.end)));
}

function isBefore(left: PositionLike, right: PositionLike): boolean {
  return left.line < right.line
    || (left.line === right.line && left.character < right.character);
}
