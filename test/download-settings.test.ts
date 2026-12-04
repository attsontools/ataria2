import { describe, expect, it } from 'vitest';

import { createDownloadSettingsModel } from '../src/frontend/downloadSettings';
import type { DownloadHost } from '../src/frontend/host';

function createHost(request: (method: string, params?: unknown) => Promise<unknown>): DownloadHost {
  return {
    mode: 'plugin',
    initialize: async () => 'dark',
    request: async <T>(method: string, params?: unknown) => await request(method, params) as T,
    subscribe: () => () => undefined,
    subscribeActivation: () => () => undefined,
    pickDirectory: async () => null,
    dispose: () => undefined
  };
}

describe('download settings model', () => {
  it('loads the stored address and exposes loading state until the host responds', async () => {
    let complete!: (value: unknown) => void;
    const host = createHost(async (method, params) => {
      expect(method).toBe('download.settings.get');
      expect(params).toEqual({});
      return await new Promise((resolve) => { complete = resolve; });
    });
    const model = createDownloadSettingsModel(host);
    const loading = model.load();
    expect(model.loading.value).toBe(true);
    complete({ githubAcceleratorUrl: 'https://saved.example/base/' });
    await loading;
    expect(model.value.value).toBe('https://saved.example/base/');
    expect(model.savedValue.value).toBe('https://saved.example/base/');
    expect(model.loading.value).toBe(false);
    expect(model.error.value).toBe('');
  });

  it('saves the edited address and adopts the normalized response', async () => {
    let complete!: (value: unknown) => void;
    const model = createDownloadSettingsModel(createHost(async (method, params) => {
      expect(method).toBe('download.settings.update');
      expect(params).toEqual({ settings: { githubAcceleratorUrl: 'https://mirror.example/base' } });
      return await new Promise((resolve) => { complete = resolve; });
    }));
    model.value.value = 'https://mirror.example/base';
    const saving = model.save();
    expect(model.saving.value).toBe(true);
    complete({ githubAcceleratorUrl: 'https://mirror.example/base/' });
    await saving;
    expect(model.value.value).toBe('https://mirror.example/base/');
    expect(model.savedValue.value).toBe('https://mirror.example/base/');
    expect(model.saving.value).toBe(false);
  });

  it('restores the default by persisting it through the host', async () => {
    const model = createDownloadSettingsModel(createHost(async (method, params) => {
      expect(method).toBe('download.settings.update');
      expect(params).toEqual({ settings: { githubAcceleratorUrl: 'https://gh-proxy.com/' } });
      return { githubAcceleratorUrl: 'https://gh-proxy.com/' };
    }));
    model.value.value = 'https://custom.example/';
    await model.restoreDefault();
    expect(model.value.value).toBe('https://gh-proxy.com/');
    expect(model.savedValue.value).toBe('https://gh-proxy.com/');
  });

  it('allows an empty address to disable acceleration', async () => {
    const model = createDownloadSettingsModel(createHost(async (_method, params) => {
      expect(params).toEqual({ settings: { githubAcceleratorUrl: '' } });
      return { githubAcceleratorUrl: '' };
    }));
    model.value.value = '';
    await model.save();
    expect(model.savedValue.value).toBe('');
    expect(model.error.value).toBe('');
  });

  it('rolls a failed save back to the stored address and keeps its own error', async () => {
    const model = createDownloadSettingsModel(createHost(async (method) => {
      if (method === 'download.settings.get') return { githubAcceleratorUrl: 'https://saved.example/' };
      throw { code: 'DOWNLOAD_SERVICE_INVALID_PARAMS', message: 'HTTPS required' };
    }));
    await model.load();
    model.value.value = 'http://unsafe.example/';
    await expect(model.save()).resolves.toBeUndefined();
    expect(model.value.value).toBe('https://saved.example/');
    expect(model.savedValue.value).toBe('https://saved.example/');
    expect(model.error.value).toBe('DOWNLOAD_SERVICE_INVALID_PARAMS: HTTPS required');
    expect(model.saving.value).toBe(false);
  });

  it('preserves the saved address if restoring the default fails', async () => {
    const model = createDownloadSettingsModel(createHost(async (method) => {
      if (method === 'download.settings.get') return { githubAcceleratorUrl: 'https://saved.example/' };
      throw new Error('storage unavailable');
    }));
    await model.load();
    await model.restoreDefault();
    expect(model.value.value).toBe('https://saved.example/');
    expect(model.savedValue.value).toBe('https://saved.example/');
    expect(model.error.value).toBe('storage unavailable');
  });

  it('contains load failures independently so task loading and downloads can continue', async () => {
    let failSettings = true;
    const host = createHost(async (method) => {
      if (method === 'download.settings.get') {
        if (failSettings) throw new Error('settings unavailable');
        return { githubAcceleratorUrl: 'https://recovered.example/' };
      }
      if (method === 'download.tasks.list') return { tasks: [] };
      if (method === 'download.tasks.start') return { id: 'task-1' };
      throw new Error(`Unexpected method: ${method}`);
    });
    const model = createDownloadSettingsModel(host);
    const [, tasks] = await Promise.all([model.load(), host.request('download.tasks.list')]);
    expect(tasks).toEqual({ tasks: [] });
    expect(model.error.value).toBe('settings unavailable');
    expect(model.loading.value).toBe(false);
    await expect(host.request('download.tasks.start')).resolves.toEqual({ id: 'task-1' });
    expect(model.error.value).toBe('settings unavailable');
    failSettings = false;
    await model.load();
    expect(model.error.value).toBe('');
    expect(model.savedValue.value).toBe('https://recovered.example/');
  });
});
