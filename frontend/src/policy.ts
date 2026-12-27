import { all, type Row } from './api';
export type Mode = 'off' | 'hint' | 'manual' | 'required';
export type Binding = {
  agent_version_id: string;
  commit: Mode;
  pr: Mode;
  premerge: Mode;
  include: string[];
  exclude: string[];
  events: string[];
  dependency_only: boolean;
};
export type Policy = {
  bindings: Binding[];
  branches: { source: string; target: string; priority: number; bindings: Binding[] }[];
  commit_mode: string;
  exceptions: boolean;
  approvers: string[];
  mentions?: Record<string, string>;
};
export const stages = ['commit', 'pr', 'premerge'] as const;
export const emptyBinding = (id: string): Binding => ({
  agent_version_id: id,
  commit: 'off',
  pr: 'off',
  premerge: 'off',
  include: [],
  exclude: [],
  events: [],
  dependency_only: false,
});
export async function versions(sid: string) {
  const agents = await all('/agents', { space_id: sid });
  const versions: Row[] = [];
  const published = agents.filter((a) => a.latest_version_id);
  for (let i = 0; i < published.length; i += 5) {
    const groups = await Promise.all(
      published.slice(i, i + 5).map(async (agent) => {
        const rows = await all('/agents/' + agent.id + '/versions');
        return rows.map((row) => ({
          id: row.id,
          name: agent.name + ' · v' + row.version,
          builtin: agent.builtin,
          active: agent.active,
        }));
      }),
    );
    versions.push(...groups.flat());
  }
  return versions;
}
export function commitOnly(policy: Policy) {
  policy.exceptions = false;
  delete policy.mentions;
  for (const group of [policy, ...policy.branches]) {
    for (const binding of group.bindings) {
      binding.pr = 'off';
      binding.premerge = 'off';
      // A PR-only trigger must never become an unrestricted Push trigger.
      if (binding.events?.includes('pull')) {
        if (!binding.events.includes('push')) binding.commit = 'off';
        binding.events = binding.events.filter((event) => event === 'push');
      }
    }
  }
}
export function initial(rows: Row[]): Policy {
  const bindings = rows
    .filter((r) => r.builtin && r.active)
    .map((r) => {
      const b = emptyBinding(r.id);
      if (['license', 'security', 'quality'].includes(r.builtin)) b.commit = 'hint';
      b.pr = r.builtin === 'license' ? 'manual' : 'hint';
      if (['license', 'security', 'dependency'].includes(r.builtin)) b.premerge = 'required';
      return b;
    });
  return { bindings, branches: [], commit_mode: 'each', exceptions: false, approvers: [] };
}
export const clone = <T>(v: T): T => JSON.parse(JSON.stringify(v));
