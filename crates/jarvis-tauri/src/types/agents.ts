export type Agent = 'codebuddy' | 'doubao' | 'antigravity' | 'codex' | 'orca' | 'goose' | 'opencode' | 'openclaw' | 'custom';
export interface CustomAgentSpec {
  id: string;
  display_name: string;
  executable: string;
  args_template: string[];
}
export interface ExternalAgentsConfig {
  permission_mode: 'read_only' | 'guided_write';
  enabled: boolean;
  preferred_agent: Agent;
  codebuddy_model: string;
  doubao_model?: string;
  orca_default_target: string;
  custom_agents: CustomAgentSpec[];
}
export const DEFAULT_EXTERNAL_AGENTS: ExternalAgentsConfig = {
  enabled: true, permission_mode: 'read_only', preferred_agent: 'codebuddy', codebuddy_model: 'hy4flash-free', doubao_model: '',
  orca_default_target: '龙娘的后端构建', custom_agents: [],
};
export const AGENT_NAMES: Record<Agent, string> = {
  codebuddy: 'CodeBuddy / WorkBuddy', doubao: '豆包 CLI', antigravity: 'Antigravity / 反重力', codex: 'Codex', orca: 'Orca',
  custom: '自定义 CLI', goose: 'Goose / 大鹅', opencode: 'OpenCode', openclaw: 'OpenClaw / 龙虾',
};
export interface AgentDetection { agent: Agent; available: boolean }
export type AgentTaskState = 'pending_approval' | 'running' | 'awaiting_callback' | 'succeeded' | 'failed' | 'cancelled' | 'expired';
export interface AgentTask {
  export_to_desktop?: boolean; output_path?: string | null;
  task_preview: string; target: string | null;
  id: string; agent: Agent; approval: 'l0' | 'l1'; state: AgentTaskState;
  created_at_ms: number; deadline_ms: number; summary: string | null; error: string | null; announced: boolean;
}
export interface PendingToolApproval { kind?: 'save_backup' | 'musicdl_install' | 'musicdl' | 'desktop_save' | 'mcp_tool' | 'minecraft_shader' | null; markdown_preview?: string | null; export_to_desktop?: boolean; task_id: string; agent: Agent; expires_at_ms: number; task_preview: string; target: string | null }
export type AgentCommand =
  | { cmd: 'detect_external_agents' }
  | { cmd: 'dispatch_external_agent'; payload: { agent: Agent; task: string; export_to_desktop?: boolean; model?: string; target?: string } }
  | { cmd: 'resolve_tool_approval'; payload: { task_id: string; accept: boolean } }
  | { cmd: 'cancel_agent_task'; payload: { task_id: string } }
  | { cmd: 'list_agent_tasks' };
export const AGENT_TASK_LABELS: Record<AgentTaskState, string> = {
  pending_approval: '等待审批', running: '执行中', awaiting_callback: '等待回调', succeeded: '已完成',
  failed: '失败', cancelled: '已取消', expired: '已过期',
};
export const isAgentTaskActive = (task: AgentTask) => ['pending_approval', 'running', 'awaiting_callback'].includes(task.state);
