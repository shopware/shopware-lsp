export interface RunOrderEntry {
  className: string;
  method?: string;
  service?: string;
  priority?: number;
  prioritySource?: string;
  origin: string;
  own?: boolean;
  target?: boolean;
  orderUncertain?: boolean;
  wraps?: string[];
  reason?: string;
  fileUri?: string;
  line?: number;
  registeredUri?: string;
  registeredLine?: number;
}

export interface RunOrderChain {
  kind: string;
  name: string;
  title: string;
  entries: RunOrderEntry[];
  inactive?: RunOrderEntry[];
}

export interface RunOrder {
  target?: {label: string};
  chains?: RunOrderChain[];
  notes?: string[];
  error?: string;
  similar?: string[];
}

export interface Location {
  uri: string;
  line: number;
}

/** One line of the picker, or the heading of the lines after it. */
export interface RunOrderRow {
  label: string;
  heading?: boolean;
  description?: string;
  detail?: string;
  source?: Location;
  registration?: Location;
}

function location(uri?: string, line?: number): Location | undefined {
  return uri ? {uri, line: line ?? 1} : undefined;
}

function shortName(name: string): string {
  return name.split('\\').pop() || name;
}

function row(entry: RunOrderEntry, position: string): RunOrderRow {
  const method = entry.method ? `::${entry.method}()` : '';
  const description = [entry.origin];
  if (entry.prioritySource) {
    description.push(`priority ${entry.prioritySource}, counted as 0`);
  } else if (entry.priority !== undefined) {
    description.push(`priority ${entry.priority}`);
  }
  if (entry.orderUncertain) {
    description.push('order among equals assumed');
  }
  const wraps = entry.wraps?.length
    ? `Decorates ${entry.wraps.map(shortName).join(', ')}`
    : undefined;
  return {
    label: `${entry.own ? '$(star-full) ' : ''}${position}${shortName(entry.className)}${method}`,
    description: description.join(' · '),
    detail: entry.reason || wraps,
    source: location(entry.fileUri, entry.line),
    registration: location(entry.registeredUri, entry.registeredLine),
  };
}

/** The chains as the lines of a picker, in the order they run. */
export function runOrderRows(chains: RunOrderChain[]): RunOrderRow[] {
  const rows: RunOrderRow[] = [];
  for (const chain of chains) {
    rows.push({label: chain.title, heading: true});
    chain.entries.forEach((entry, index) => {
      rows.push(row(entry, `${index + 1}. `));
    });
    if (chain.inactive?.length) {
      rows.push({label: 'Never runs', heading: true});
      rows.push(...chain.inactive.map(entry => row(entry, '')));
    }
  }
  return rows;
}
