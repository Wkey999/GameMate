export type McpTransport =
  | { kind: 'stdio'; command: string; args: string[]; env?: Record<string, string> }
  | { kind: 'streamable_http'; url: string; headers?: Record<string, string> };
export interface McpServerConfig { id: string; name: string; enabled: boolean; transport: McpTransport; trusted_l0_tools: string[] }
export interface McpConfig { enabled: boolean; servers: McpServerConfig[] }
export interface McpDiscoveredTool { name: string; description: string; trusted_l0: boolean }
export interface McpServerStatus { id: string; name: string; enabled: boolean; transport_kind: McpTransport['kind']; connecting?: boolean; connected: boolean; tools: McpDiscoveredTool[]; last_error: string | null }
export const DEFAULT_MCP: McpConfig = { enabled: true, servers: [] };
export function mcpTileState(enabled: boolean, server: McpServerConfig, status?: McpServerStatus) {
  if (!enabled || !server.enabled) return '已关闭';
  if (status?.connecting) return '连接中';
  if (status?.connected) return '已连接';
  return status?.last_error ? '连接失败' : '未连接';
}
export type McpCommand =
  | { cmd: 'refresh_mcp_servers' }
  | { cmd: 'refresh_mcp_server'; payload: { server_id: string } }
  | { cmd: 'disconnect_mcp_server'; payload: { server_id: string } };
