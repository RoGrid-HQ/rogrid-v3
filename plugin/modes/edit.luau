--!strict

local Config = require("../config")
local Session = require("../session")
local Types = require("../types")
local Widget = require("../ui/widget")

local EditMode = {}

function EditMode.start(plugin: Plugin): () -> ()
	local toolbar = plugin:CreateToolbar(Config.TOOLBAR_NAME)
	local toggleButton = toolbar:CreateButton(
		Config.TOGGLE_BUTTON_ID,
		Config.TOGGLE_BUTTON_TOOLTIP,
		"",
		Config.TOGGLE_BUTTON_LABEL
	)
	toggleButton.ClickableWhenViewportHidden = true

	local dockWidget = plugin:CreateDockWidgetPluginGui(
		Config.WIDGET_ID,
		DockWidgetPluginGuiInfo.new(
			Enum.InitialDockState.Float,
			false,
			false,
			Config.WIDGET_DEFAULT_WIDTH,
			Config.WIDGET_DEFAULT_HEIGHT,
			Config.WIDGET_MIN_WIDTH,
			Config.WIDGET_MIN_HEIGHT
		)
	)
	dockWidget.Title = Config.WIDGET_TITLE
	dockWidget.Name = Config.WIDGET_ID

	local widgetHandle: Widget.WidgetHandle? = nil
	local session = Session.create({
		plugin = plugin,
		onChange = function(state: Types.ViewState)
			if widgetHandle then
				widgetHandle.render(state)
			end
		end,
	})

	widgetHandle = Widget.mount(dockWidget, {
		onConnect = session.connect,
		onDisconnect = session.disconnect,
		onSetHost = session.setHost,
		onSetPort = session.setPort,
		onToggleAutoConnect = session.toggleAutoConnect,
	})

	local function syncButtonActive()
		toggleButton:SetActive(dockWidget.Enabled)
	end

	local clickConn = toggleButton.Click:Connect(function()
		dockWidget.Enabled = not dockWidget.Enabled
		syncButtonActive()
	end)
	local enabledConn = dockWidget:GetPropertyChangedSignal("Enabled"):Connect(syncButtonActive)

	syncButtonActive()
	widgetHandle.render(session.getState())

	return function()
		clickConn:Disconnect()
		enabledConn:Disconnect()
		session.destroy()
		if widgetHandle then
			widgetHandle.destroy()
		end
		dockWidget:Destroy()
	end
end

return EditMode
