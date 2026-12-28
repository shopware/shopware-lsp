/**
 * The colors of variables. VS Code's SCSS support knows the ones that are
 * written out, and a second provider would show their swatch twice.
 */
export function variableColors<T>(colors: T[], text: (color: T) => string): T[] {
  return colors.filter(color => text(color).startsWith('$'));
}
