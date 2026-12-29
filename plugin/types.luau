--!strict

export type StudioMode = "edit" | "play_server"

export type ConnectionStatus = "disconnected" | "connecting" | "connected" | "error"

export type CompileStatus = "unknown" | "ok" | "error"

export type StudioIdentity = {
	instanceId: string,
	build: string?,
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
	identity: StudioIdentity,
	server: ServerInfo?,
	lastError: string?,
}

export type WidgetActions = {
	onConnect: () -> (),
	onDisconnect: () -> (),
	onSetHost: (host: string) -> (),
	onSetPort: (port: number) -> (),
}

return {}
