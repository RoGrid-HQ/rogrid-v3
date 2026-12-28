--!strict

export type StudioMode = "edit" | "play_server" | "play_client"

export type ConnectionStatus = "disconnected" | "connecting" | "connected" | "error"

export type CompileStatus = "unknown" | "ok" | "error"

export type StudioIdentity = {
	instanceId: string,
	mode: StudioMode,
	place: string?,
	project: string?,
	placeId: number,
	gameId: number,
}

export type SyncInfo = {
	tool: "rojo" | "argon",
	port: number,
}

export type ServerInfo = {
	sync: SyncInfo?,
	project: string?,
	places: { string },
	compileStatus: CompileStatus,
	errorCount: number,
}

export type ViewState = {
	status: ConnectionStatus,
	host: string,
	port: number,
	autoConnect: boolean,
	identity: StudioIdentity,
	server: ServerInfo?,
	lastError: string?,
}

export type WidgetActions = {
	onConnect: () -> (),
	onDisconnect: () -> (),
	onSetHost: (host: string) -> (),
	onSetPort: (port: number) -> (),
	onToggleAutoConnect: () -> (),
}

return {}
