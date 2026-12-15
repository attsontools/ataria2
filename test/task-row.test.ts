import { describe, expect, it } from 'vitest';
import { h } from 'vue';
import { renderToString } from 'vue/server-renderer';

import TaskRow from '../src/components/TaskRow.vue';
import { mergeTaskEvent } from '../src/frontend/downloadState';
import type { DownloadTask } from '../src/frontend/host';

const task: DownloadTask = {
  id: 'dl-1',
  url: 'https://example.com/archive.zip',
  downloadDir: '/tmp',
  createdAt: '2026-11-14 10:00:00',
  status: 'running',
  progress: 25,
  speed: '4.2MiB',
  eta: '3m35s'
};

function renderRow(task: DownloadTask) {
  return renderToString(h(TaskRow, { task }));
}

describe('task download speed', () => {
  it('updates the rate even when the progress percentage has not changed', async () => {
    const initial = await renderRow(task);
    expect(initial).toContain('下载速度 4.2MiB/s');
    expect(initial).toContain('ETA 3m35s');
    expect(initial).toContain('25%');

    const updated = mergeTaskEvent(task, {
      id: task.id, status: 'running', progress: 25, speed: '512KiB/s'
    });
    const html = await renderRow(updated);
    expect(html).toContain('下载速度 512KiB/s');
    expect(html).not.toContain('/s/s');
    expect(html).not.toContain('4.2MiB');
  });

  it('distinguishes a zero rate from a missing reading', async () => {
    expect(await renderRow({ ...task, speed: '0B' })).toContain('下载速度 0B/s');
    expect(await renderRow({ ...task, speed: null })).toContain('—');
  });

  it.each(['queued', 'completed', 'failed', 'cancelled'] as const)(
    'hides stale speed when the task is %s',
    async (status) => {
      const html = await renderRow({ ...task, status });
      expect(html).not.toContain('4.2MiB');
      expect(html).toContain('—');
    }
  );
});
