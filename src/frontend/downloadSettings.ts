import { ref, type Ref } from 'vue';

import type { DownloadHost, DownloadSettings } from './host';

const DEFAULT_GITHUB_ACCELERATOR_URL = 'https://gh-proxy.com/';

export interface DownloadSettingsModel {
  value: Ref<string>;
  savedValue: Ref<string>;
  loading: Ref<boolean>;
  saving: Ref<boolean>;
  error: Ref<string>;
  load(): Promise<void>;
  save(): Promise<void>;
  restoreDefault(): Promise<void>;
}

export function createDownloadSettingsModel(host: DownloadHost): DownloadSettingsModel {
  const value = ref('');
  const savedValue = ref('');
  const loading = ref(false);
  const saving = ref(false);
  const error = ref('');

  function apply(settings: DownloadSettings) {
    value.value = settings.githubAcceleratorUrl;
    savedValue.value = settings.githubAcceleratorUrl;
  }

  async function load() {
    loading.value = true;
    error.value = '';
    try {
      apply(await host.request<DownloadSettings>('download.settings.get', {}));
    } catch (cause) {
      error.value = formatError(cause);
    } finally {
      loading.value = false;
    }
  }

  async function persist(githubAcceleratorUrl: string) {
    saving.value = true;
    error.value = '';
    try {
      apply(await host.request<DownloadSettings>('download.settings.update', {
        settings: { githubAcceleratorUrl }
      }));
    } catch (cause) {
      value.value = savedValue.value;
      error.value = formatError(cause);
    } finally {
      saving.value = false;
    }
  }

  return {
    value,
    savedValue,
    loading,
    saving,
    error,
    load,
    save: () => persist(value.value),
    restoreDefault: () => persist(DEFAULT_GITHUB_ACCELERATOR_URL)
  };
}

function formatError(error: unknown): string {
  if (error instanceof Error) return error.message;
  if (typeof error === 'object' && error !== null) {
    const value = error as { code?: unknown; message?: unknown };
    if (typeof value.message === 'string') {
      return typeof value.code === 'string' ? `${value.code}: ${value.message}` : value.message;
    }
  }
  return String(error);
}
