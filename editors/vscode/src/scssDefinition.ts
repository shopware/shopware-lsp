import * as vscode from 'vscode';
import type {DefinitionMiddleware} from 'vscode-languageclient/node';
import {withoutKnownDefinitions} from './scssDefinitionModel';

/** Leaves the definitions VS Code's own SCSS support finds to it. */
export function scssDefinitionMiddleware(): DefinitionMiddleware {
  const asking = new Set<string>();
  return {
    provideDefinition: async (document, position, token, next) => {
      const key = `${document.uri.toString()}#${position.line}:${position.character}`;
      // Asked by the command below: only the other providers matter.
      if (asking.has(key)) return undefined;
      const result = await next(document, position, token);
      if (document.languageId !== 'scss' || !result) return result;
      const definitions = (Array.isArray(result) ? result : [result])
        .filter((definition): definition is vscode.Location => 'range' in definition);
      const uri = document.uri.toString();
      if (!definitions.some(definition => definition.uri.toString() === uri)) return result;
      asking.add(key);
      try {
        const others = await vscode.commands.executeCommand<(vscode.Location | vscode.LocationLink)[]>(
          'vscode.executeDefinitionProvider', document.uri, position);
        return withoutKnownDefinitions(definitions, (others ?? []).map(other =>
          'targetUri' in other ? {uri: other.targetUri, range: other.targetRange} : other));
      } finally {
        asking.delete(key);
      }
    },
  };
}
