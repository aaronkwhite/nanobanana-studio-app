// Mirrors src-tauri/src/engine/types.rs. Change both together.
export type Actor = { kind: 'you' } | { kind: 'agent'; id: string; name: string };
export type When = 'now' | 'batch';
export interface ImageOptions {
	model: string;
	size: string;
	shape: string;
	when: When;
}
export type Step =
	| { kind: 'write_prompts'; instructions: string; per_idea: number }
	| { kind: 'generate'; guardrails: string[]; options: ImageOptions; references: string[] }
	| { kind: 'approve'; person_only: boolean }
	| { kind: 'upscale'; size: string; when: When }
	| { kind: 'export'; folder: string | null; name_pattern: string };
export type StepKind = Step['kind'];
export interface Workflow {
	id: string;
	name: string;
	description: string;
	steps: Step[];
	built_in: boolean;
	made_by: Actor;
	updated_at: string;
}
export type Column = 'todo' | 'making' | 'needs_you' | 'enlarging' | 'done';
export interface Job {
	id: string;
	name: string;
	kind: 'board' | 'create';
	workflow_id: string | null;
	workflow_name: string;
	steps: Step[];
	started_by: Actor;
	column: Column;
	say: string;
	total: number;
	made: number;
	cost_so_far: number;
	cost_max: number;
	created_at: string;
	finished_at: string | null;
	cards: Card[];
}
export type CardState =
	| 'waiting'
	| 'working'
	| 'needs_you'
	| 'needs_agent'
	| 'failed'
	| 'unclear'
	| 'rejected'
	| 'cancelled'
	| 'done';
export interface Card {
	id: string;
	job_id: string;
	name: string;
	idea: string;
	prompt: string;
	guardrails: string[];
	options: ImageOptions;
	references: Reference[];
	state: CardState;
	step: string;
	say: string;
	error: string | null;
	current: string | null;
	versions: Version[];
	notes: Note[];
	with_agent: { name: string; since: string } | null;
	/** What approving, going ahead or trying again costs. Null on a failed card: Google blocked it, so the prompt has to change. */
	next_cost: number | null;
	/** What follows a new picture by itself, such as enlarging in a workflow without an approval. */
	follow_cost: number;
	history: HistoryEvent[];
}
export interface Version {
	id: string;
	number: number;
	kind: string;
	/** The version a change was made from. Null for a new prompt. */
	base: string | null;
	ask: string;
	state: 'making' | 'ready' | 'failed' | 'unclear';
	error: string | null;
	path: string | null;
	thumb: string | null;
	width: number | null;
	height: number | null;
	options: ImageOptions;
	cost: number;
	batch_id: string | null;
	asked_by: Actor;
	created_at: string;
}
/** The type of an exported file. */
export type FileType = 'as_made' | 'png' | 'jpeg';
export interface Reference {
	id: string;
	name: string;
	path: string;
	thumb: string;
}
export interface Note {
	id: string;
	by: Actor;
	text: string;
	created_at: string;
}
export interface HistoryEvent {
	at: string;
	by: Actor;
	text: string;
	cost: number | null;
}
export interface Request {
	id: string;
	agent: string;
	action: string;
	title: string;
	text: string;
	max_cost: number;
	/** The pictures it is about. */
	card_ids: string[];
	created_at: string;
	expires_at: string;
}
export interface Batch {
	id: string;
	kind: string;
	state: 'sending' | 'at_google' | 'saving' | 'done' | 'failed' | 'cancelled' | 'unclear';
	/** Google was asked to stop it and has not answered yet. */
	stopping: boolean;
	google_state: string | null;
	count: number;
	saved: number;
	names: string[];
	job_ids: string[];
	sent_at: string | null;
	last_checked: string | null;
	next_check: string | null;
	cost: number;
}
export type Permission = 'allow' | 'ask' | 'never';
export interface Permissions {
	look: Permission;
	make: Permission;
	start: Permission;
	approve: Permission;
	edit_workflow: Permission;
}
export interface Settings {
	appearance: string;
	image_folder: string;
	shortcuts: boolean;
	defaults: ImageOptions;
	default_guardrails: string[];
	agents_enabled: boolean;
	permissions: Permissions;
	limits: { agent_start: number; agents_day: number; everyone_day: number };
	notify: { needs_you: boolean; agent_asks: boolean; finished: boolean; limit: boolean };
	paused: boolean;
}
export interface AgentConnection {
	id: string;
	name: string;
	connected: boolean;
	installed: boolean;
	last_active: string | null;
	running: number;
	waiting: number;
}
export interface ModelInfo {
	id: string;
	name: string;
	can_upscale: boolean;
	shapes: string[];
	prices: { size: string; now: number; batch: number }[];
	/** For each picture sent along. */
	reference: { now: number; batch: number };
}
export interface Snapshot {
	jobs: Job[];
	workflows: Workflow[];
	requests: Request[];
	batches: Batch[];
	agents: AgentConnection[];
	settings: Settings;
	spend: { today: number; agents_today: number };
	key: { has_key: boolean; last_worked: string | null };
	models: ModelInfo[];
	offline: boolean;
}
export interface MakeRequest {
	card_id: string | null;
	mode: 'new' | 'change';
	base_version: string | null;
	text: string;
	guardrails: string[];
	references: string[];
	options: ImageOptions;
}
export interface StartRequest {
	name: string | null;
	workflow_id: string;
	ideas: string[];
	when: When | null;
	model: string | null;
	start: boolean;
}
export interface Estimate {
	pictures: number;
	until_approval: number;
	if_all_approved: number;
}
export type Decision = 'approve' | 'reject' | 'restore';
export interface ConnectPreview {
	path: string;
	change: string;
	restart_needed: boolean;
	note: string;
}
