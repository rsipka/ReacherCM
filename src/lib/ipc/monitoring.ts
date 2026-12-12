import { invoke } from '@tauri-apps/api/core';

export interface SystemStats {
  cpu: number;
  ram: number;
  ramTotal: number;
  ramUsed: number;
  disk: number;
  users: string[];
  netUp: number;
  netDown: number;
  /** °C, where the device reports it (MikroTik). */
  temperature?: number;
  /** Volts, where the device reports it (MikroTik). */
  voltage?: number;
  /** As the device words it (MikroTik, e.g. 1w2d03:04:05). */
  uptime?: string;
  /** Monitoring gave up for this session (the host did not answer). */
  unavailable?: boolean;
}

/** `os` is the host's detected OS: a MikroTik is read with RouterOS
 *  commands from the start. */
export async function monitoringStart(connectionId: string, os?: string | null): Promise<void> {
  return invoke('monitoring_start', { connectionId, os: os ?? null });
}

export async function monitoringStop(connectionId: string): Promise<void> {
  return invoke('monitoring_stop', { connectionId });
}

export async function monitoringGetStats(connectionId: string): Promise<SystemStats> {
  return invoke<SystemStats>('monitoring_get_stats', { connectionId });
}

export async function monitoringStartWsl(connectionId: string, distro: string): Promise<void> {
  return invoke('monitoring_start_wsl', { connectionId, distro });
}
