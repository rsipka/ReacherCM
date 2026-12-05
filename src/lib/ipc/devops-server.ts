import { invoke } from '@tauri-apps/api/core';

/** The server a DevOps project runs on: a saved SSH session and a folder there. */
export interface RunServer {
	sessionId: string;
	/** Empty: `~/.reachercm/<tool>/<project id>`. */
	folder: string;
}

export type ServerTool = 'tofu' | 'ansible';

export interface ServerTools {
	server: string;
	found: { program: string; version: string }[];
}

/** Which of the tool's programs the server has. Connects if needed. */
export function devopsServerCheck(tool: ServerTool, sessionId: string): Promise<ServerTools> {
	return invoke<ServerTools>('devops_server_check', { tool, sessionId });
}

/** The folder in the app's own storage for a project's files on a phone or tablet. */
export function devopsDeviceFolder(tool: ServerTool, projectId: string): Promise<string> {
	return invoke<string>('devops_device_folder', { tool, projectId });
}
