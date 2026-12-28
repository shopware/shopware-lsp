import * as vscode from 'vscode';
import type {ColorProviderMiddleware} from 'vscode-languageclient/node';
import {variableColors} from './scssColorsModel';

/** Leaves the colors VS Code's own SCSS support shows to it. */
export function scssColorMiddleware(): ColorProviderMiddleware {
  return {
    provideDocumentColors: async (document, token, next) => {
      const colors = await next(document, token);
      if (document.languageId !== 'scss' || !colors
        || !vscode.extensions.getExtension('vscode.css-language-features')) return colors;
      return variableColors(colors, color => document.getText(color.range));
    },
  };
}
