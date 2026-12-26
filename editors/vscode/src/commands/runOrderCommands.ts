import * as vscode from 'vscode';
import type {ClientState} from '../clientState';
import {Location, RunOrder, RunOrderRow, runOrderRows} from '../runOrder';
import {openLocation} from './scaffoldCommands';

interface RunOrderItem extends vscode.QuickPickItem {
  row: RunOrderRow;
}

function runOrderItem(row: RunOrderRow): RunOrderItem {
  if (row.heading) {
    return {label: row.label, kind: vscode.QuickPickItemKind.Separator, row};
  }
  return {
    label: row.label,
    description: row.description,
    detail: row.detail,
    buttons: row.registration
      ? [{iconPath: new vscode.ThemeIcon('gear'), tooltip: 'Open registration'}]
      : [],
    row,
  };
}

function pickLocation(
  title: string,
  placeholder: string,
  rows: RunOrderRow[],
): Promise<Location | undefined> {
  return new Promise(resolve => {
    const picker = vscode.window.createQuickPick<RunOrderItem>();
    picker.title = title;
    picker.placeholder = placeholder;
    picker.matchOnDescription = true;
    picker.items = rows.map(runOrderItem);
    picker.onDidAccept(() => {
      const row = picker.selectedItems[0]?.row;
      resolve(row?.source ?? row?.registration);
      picker.hide();
    });
    picker.onDidTriggerItemButton(({item}) => {
      resolve(item.row.registration);
      picker.hide();
    });
    picker.onDidHide(() => {
      resolve(undefined);
      picker.dispose();
    });
    picker.show();
  });
}

async function showRunOrder(
  clientState: ClientState,
  requestedTarget?: string,
  sourceUri?: string,
): Promise<void> {
  const target = requestedTarget ?? await vscode.window.showInputBox({
    title: 'What Runs Here, in What Order?',
    prompt: 'Event, service tag, route name, service ID or class',
    placeHolder: 'shopware.cart.processor',
  });
  if (!target?.trim()) {
    return;
  }
  const uri = sourceUri
    ? vscode.Uri.parse(sourceUri)
    : vscode.window.activeTextEditor?.document.uri
      ?? vscode.workspace.workspaceFolders?.[0]?.uri;
  const languageClient = uri && clientState.clientForUri(uri);
  if (!languageClient) {
    throw new Error('Shopware LSP is not running');
  }
  const found = await languageClient.sendRequest<RunOrder>(
    'shopware/run-order/get',
    {target: target.trim()},
  );
  if (found.error) {
    const similar = found.similar?.length
      ? `. Similar names: ${found.similar.join(', ')}`
      : '';
    vscode.window.showWarningMessage(`${found.error}${similar}`);
    return;
  }
  const label = found.target?.label || target;
  const notes = found.notes?.join(' ') ?? '';
  const rows = runOrderRows(found.chains ?? []);
  if (rows.every(row => row.heading)) {
    vscode.window.showInformationMessage(
      `Nothing else runs for ${label}. ${notes}`.trim(),
    );
    return;
  }
  const selected = await pickLocation(
    `What runs for ${label}, in what order?`,
    notes || 'Choose an entry to open it',
    rows,
  );
  if (selected) {
    await openLocation(selected);
  }
}

export function registerRunOrderCommands(
  context: vscode.ExtensionContext,
  clientState: ClientState,
): void {
  context.subscriptions.push(vscode.commands.registerCommand(
    'shopware.showRunOrder',
    async (target?: string, sourceUri?: string) => {
      try {
        await showRunOrder(clientState, target, sourceUri);
      } catch (error) {
        vscode.window.showErrorMessage(`Failed to show the run order: ${error}`);
      }
    },
  ));
}
