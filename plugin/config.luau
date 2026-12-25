--!strict

local Config = {
	PLUGIN_NAME = "RoGrid",
	TOOLBAR_NAME = "RoGrid",
	TOGGLE_BUTTON_ID = "RoGridToggle",
	TOGGLE_BUTTON_LABEL = "RoGrid",
	TOGGLE_BUTTON_TOOLTIP = "Open the RoGrid Studio Companion",
	WIDGET_ID = "RoGridCompanionWidget",
	WIDGET_TITLE = "RoGrid",

	WIDGET_DEFAULT_WIDTH = 300,
	WIDGET_DEFAULT_HEIGHT = 166,
	WIDGET_MIN_WIDTH = 300,
	WIDGET_MIN_HEIGHT = 166,

	PROTOCOL_VERSION = 1,
	DEFAULT_HOST = "127.0.0.1",
	DEFAULT_PORT = 34873,
	MIN_PORT = 1,
	MAX_PORT = 65535,

	HEARTBEAT_INTERVAL_SEC = 5,
	HANDSHAKE_TIMEOUT_SEC = 10,
	RECONNECT_INTERVAL_SEC = 2,
	WS_PATH = "/v1/ws",

	ROGRID_FOLDER_NAME = "RoGrid",
	ATTR_PROJECT = "RoGridProject",
	ATTR_PLACE = "RoGridPlace",

	SETTINGS = {
		HOST = "rogrid.companion.host",
		PORT = "rogrid.companion.port",
		AUTO_CONNECT = "rogrid.companion.autoConnect",
		ACTIVE = "rogrid.companion.active",
	},
}

return table.freeze(Config)
