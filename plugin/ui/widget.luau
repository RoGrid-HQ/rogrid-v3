--!strict

local Artwork = require("./artwork")
local Config = require("../config")
local Primitives = require("./primitives")
local Theme = require("./theme")
local Types = require("../types")

export type ViewState = Types.ViewState
export type WidgetActions = Types.WidgetActions

export type WidgetHandle = {
	render: (state: ViewState) -> (),
	destroy: () -> (),
}

local Widget = {}

local function trim(text: string): string
	return (text:gsub("^%s+", ""):gsub("%s+$", ""))
end

function Widget.mount(container: Instance, actions: WidgetActions): WidgetHandle
	local root = Instance.new("Frame")
	root.Name = "RoGridRoot"
	root.Size = UDim2.fromScale(1, 1)
	root.BackgroundColor3 = Theme.Colors.Canvas
	root.BorderSizePixel = 0
	root.ClipsDescendants = true
	root.Parent = container

	-- Full-width card, vertically centered; grows in height automatically when compact stacking kicks in.
	local card = Instance.new("Frame")
	card.Name = "Card"
	card.AnchorPoint = Vector2.new(0, 0.5)
	card.Position = UDim2.fromScale(0, 0.5)
	card.Size = UDim2.new(1, 0, 0, 0)
	card.AutomaticSize = Enum.AutomaticSize.Y
	card.BackgroundTransparency = 1
	card.BorderSizePixel = 0
	card.ClipsDescendants = true
	card.Parent = root

	-- Decorative pixel grid anchored top-right of the card so its cutout always frames Status.
	local pixelGrid = Artwork.createPixelGrid(card)

	local content = Instance.new("Frame")
	content.Name = "Content"
	content.Size = UDim2.new(1, 0, 0, 0)
	content.AutomaticSize = Enum.AutomaticSize.Y
	content.BackgroundTransparency = 1
	content.BorderSizePixel = 0
	content.ZIndex = 2
	content.Parent = card

	Primitives.addPadding(
		content,
		Theme.Spacing.RootPadding,
		Theme.Spacing.RootPadding,
		Theme.Spacing.RootPadding,
		Theme.Spacing.RootPadding
	)

	local vertical = Instance.new("UIListLayout")
	vertical.FillDirection = Enum.FillDirection.Vertical
	vertical.SortOrder = Enum.SortOrder.LayoutOrder
	vertical.Padding = UDim.new(0, Theme.Spacing.RowGap)
	vertical.Parent = content

	-- Row 1: Header (RoGrid pixel wordmark + status text)
	local header = Instance.new("Frame")
	header.Name = "Header"
	header.LayoutOrder = 1
	header.Size = UDim2.new(1, 0, 0, Theme.Size.HeaderHeight)
	header.BackgroundTransparency = 1
	header.BorderSizePixel = 0
	header.Parent = content

	local wordmark = Artwork.createWordmark(header)
	wordmark.AnchorPoint = Vector2.new(0, 0.5)
	wordmark.Position = UDim2.fromScale(0, 0.5)

	local statusLabel = Primitives.createInlineLabel(
		header,
		"Disconnected",
		Theme.TextSize.Status,
		Theme.Colors.StatusDisconnected,
		Theme.Font.Regular
	)
	statusLabel.Name = "Status"
	statusLabel.AnchorPoint = Vector2.new(1, 0.5)
	statusLabel.Position = UDim2.fromScale(1, 0.5)
	statusLabel.TextXAlignment = Enum.TextXAlignment.Right

	-- Row 2: Terminal instruction / live project status
	local instructionRow = Instance.new("Frame")
	instructionRow.Name = "TerminalInstruction"
	instructionRow.LayoutOrder = 2
	instructionRow.Size = UDim2.new(1, 0, 0, Theme.Size.InstructionHeight)
	instructionRow.BackgroundTransparency = 1
	instructionRow.BorderSizePixel = 0
	instructionRow.ClipsDescendants = true
	instructionRow.Parent = content

	local instructionLayout = Instance.new("UIListLayout")
	instructionLayout.FillDirection = Enum.FillDirection.Horizontal
	instructionLayout.VerticalAlignment = Enum.VerticalAlignment.Center
	instructionLayout.SortOrder = Enum.SortOrder.LayoutOrder
	instructionLayout.Padding = UDim.new(0, Theme.Spacing.InstructionGap)
	instructionLayout.Parent = instructionRow

	local terminalIcon = Artwork.createTerminalIcon(instructionRow, Theme.Colors.TextSecondary)
	terminalIcon.LayoutOrder = 1

	local prefixLabel = Primitives.createInlineLabel(
		instructionRow,
		"Run",
		Theme.TextSize.Instruction,
		Theme.Colors.TextSecondary,
		Theme.Font.Regular
	)
	prefixLabel.LayoutOrder = 2

	local commandPill = Instance.new("Frame")
	commandPill.Name = "CommandPill"
	commandPill.LayoutOrder = 3
	commandPill.AutomaticSize = Enum.AutomaticSize.X
	commandPill.Size = UDim2.fromOffset(0, Theme.Size.InstructionHeight)
	commandPill.BackgroundColor3 = Theme.Colors.CommandBackground
	commandPill.BorderSizePixel = 0
	commandPill.Parent = instructionRow

	Primitives.addCorner(commandPill, Theme.Radius.Command)
	Primitives.addPadding(commandPill, 0, Theme.Spacing.CommandPadX, 0, Theme.Spacing.CommandPadX)

	local commandLabel = Primitives.createInlineLabel(
		commandPill,
		"rogrid dev",
		Theme.TextSize.Instruction,
		Theme.Colors.CommandText,
		Theme.Font.Medium
	)
	commandLabel.Size = UDim2.new(0, 0, 1, 0)
	commandLabel.AutomaticSize = Enum.AutomaticSize.X

	local suffixLabel = Primitives.createInlineLabel(
		instructionRow,
		"in your terminal",
		Theme.TextSize.Instruction,
		Theme.Colors.TextSecondary,
		Theme.Font.Regular
	)
	suffixLabel.LayoutOrder = 4

	-- Row 2 (alternate): Actionable rejection/connection error banner
	local errorLabel = Instance.new("TextLabel")
	errorLabel.Name = "ErrorBanner"
	errorLabel.LayoutOrder = 2
	errorLabel.Visible = false
	errorLabel.Size = UDim2.new(1, 0, 0, 0)
	errorLabel.AutomaticSize = Enum.AutomaticSize.Y
	errorLabel.BackgroundTransparency = 1
	errorLabel.BorderSizePixel = 0
	errorLabel.FontFace = Theme.Font.Regular
	errorLabel.TextSize = Theme.TextSize.Instruction
	errorLabel.TextColor3 = Theme.Colors.StatusDisconnected
	errorLabel.TextXAlignment = Enum.TextXAlignment.Left
	errorLabel.TextWrapped = true
	errorLabel.Text = ""
	errorLabel.Parent = content

	-- Row 3: Sync address for the connected place, separate from the Companion fields.
	local syncLabel = Primitives.createInlineLabel(
		content,
		"",
		Theme.TextSize.Instruction,
		Theme.Colors.TextSecondary,
		Theme.Font.Regular
	)
	syncLabel.Name = "SyncAddress"
	syncLabel.LayoutOrder = 3
	syncLabel.Visible = false

	-- Row 4: Development server fields (horizontal >= 296px, stacked vertically when narrow)
	local serverRow = Instance.new("Frame")
	serverRow.Name = "DevelopmentServer"
	serverRow.LayoutOrder = 4
	serverRow.Size = UDim2.new(1, 0, 0, Theme.Size.FieldHeight)
	serverRow.AutomaticSize = Enum.AutomaticSize.Y
	serverRow.BackgroundTransparency = 1
	serverRow.BorderSizePixel = 0
	serverRow.Parent = content

	local serverLayout = Instance.new("UIListLayout")
	serverLayout.FillDirection = Enum.FillDirection.Horizontal
	serverLayout.VerticalAlignment = Enum.VerticalAlignment.Center
	serverLayout.SortOrder = Enum.SortOrder.LayoutOrder
	serverLayout.Padding = UDim.new(0, Theme.Spacing.FieldRowGap)
	serverLayout.Parent = serverRow

	local lastState: ViewState? = nil

	local ipField: Primitives.ServerFieldHandle
	ipField = Primitives.createServerField(
		serverRow,
		"IPField",
		"IP",
		Config.DEFAULT_HOST,
		Theme.Colors.TextPrimary,
		function(raw: string)
			local host = trim(raw)
			if host ~= "" then
				actions.onSetHost(host)
			elseif lastState then
				ipField.setValue(lastState.host)
			end
		end
	)
	ipField.frame.LayoutOrder = 1
	local ipFlex = Instance.new("UIFlexItem")
	ipFlex.FlexMode = Enum.UIFlexMode.Fill
	ipFlex.Parent = ipField.frame

	local portField: Primitives.ServerFieldHandle
	portField = Primitives.createServerField(
		serverRow,
		"PortField",
		"Port",
		tostring(Config.DEFAULT_PORT),
		Theme.Colors.TextSecondary,
		function(raw: string)
			local parsed = tonumber(trim(raw))
			if parsed then
				actions.onSetPort(parsed)
			end
			if lastState then
				portField.setValue(tostring(lastState.port))
			end
		end
	)
	portField.frame.LayoutOrder = 2
	portField.frame.Size = UDim2.fromOffset(Theme.Size.PortFieldWidth, Theme.Size.FieldHeight)

	-- Row 5: Primary Connect / Disconnect action button
	local actionButton = Instance.new("TextButton")
	actionButton.Name = "ConnectButton"
	actionButton.LayoutOrder = 5
	actionButton.Size = UDim2.new(1, 0, 0, Theme.Size.ButtonHeight)
	actionButton.BackgroundColor3 = Theme.Colors.Accent
	actionButton.BorderSizePixel = 0
	actionButton.AutoButtonColor = false
	actionButton.Text = ""
	actionButton.Parent = content

	Primitives.addCorner(actionButton, Theme.Radius.Button)
	local buttonStroke = Primitives.addStroke(actionButton, Theme.Colors.InputBorder)
	buttonStroke.Enabled = false

	local buttonContent = Instance.new("Frame")
	buttonContent.Name = "ButtonContent"
	buttonContent.AutomaticSize = Enum.AutomaticSize.XY
	buttonContent.AnchorPoint = Vector2.new(0.5, 0.5)
	buttonContent.Position = UDim2.fromScale(0.5, 0.5)
	buttonContent.BackgroundTransparency = 1
	buttonContent.Parent = actionButton

	local buttonLayout = Instance.new("UIListLayout")
	buttonLayout.FillDirection = Enum.FillDirection.Horizontal
	buttonLayout.HorizontalAlignment = Enum.HorizontalAlignment.Center
	buttonLayout.VerticalAlignment = Enum.VerticalAlignment.Center
	buttonLayout.SortOrder = Enum.SortOrder.LayoutOrder
	buttonLayout.Padding = UDim.new(0, Theme.Spacing.ButtonContentGap)
	buttonLayout.Parent = buttonContent

	local buttonLabel = Primitives.createInlineLabel(
		buttonContent,
		"Connect",
		Theme.TextSize.Button,
		Theme.Colors.ButtonTextDark,
		Theme.Font.SemiBold
	)
	buttonLabel.LayoutOrder = 1

	local enterIcon, setEnterIconColor = Artwork.createEnterIcon(buttonContent, Theme.Colors.ButtonTextDark)
	enterIcon.LayoutOrder = 2

	local currentStatus: Types.ConnectionStatus = "disconnected"
	local hovering = false
	local isCompact = false
	local isNarrowHeader = false

	local function applyButtonColors()
		if currentStatus == "connected" then
			actionButton.BackgroundColor3 = if hovering
				then Theme.Colors.GridShade2
				else Theme.Colors.InputBackground
			buttonStroke.Enabled = true
			buttonLabel.TextColor3 = Theme.Colors.StatusDisconnected
			enterIcon.Visible = false
		elseif currentStatus == "connecting" then
			actionButton.BackgroundColor3 = Theme.Colors.GridShade2
			buttonStroke.Enabled = true
			buttonLabel.TextColor3 = Theme.Colors.TextPrimary
			enterIcon.Visible = false
		else
			actionButton.BackgroundColor3 = if hovering then Theme.Colors.AccentHover else Theme.Colors.Accent
			buttonStroke.Enabled = false
			buttonLabel.TextColor3 = Theme.Colors.ButtonTextDark
			setEnterIconColor(Theme.Colors.ButtonTextDark)
			enterIcon.Visible = true
		end
	end

	local function applyResponsiveLayout()
		local width = root.AbsoluteSize.X
		-- Ignore transient 0px size before first layout pass.
		if width <= 0 then
			return
		end

		isCompact = width < Theme.Size.CompactWidthBreakpoint
		isNarrowHeader = width < Theme.Size.NarrowHeaderBreakpoint

		if isNarrowHeader then
			header.Size = UDim2.new(1, 0, 0, Theme.Size.HeaderStackedHeight)
			wordmark.AnchorPoint = Vector2.new(0, 0)
			wordmark.Position = UDim2.fromOffset(0, 0)
			statusLabel.AnchorPoint = Vector2.new(0, 1)
			statusLabel.Position = UDim2.fromScale(0, 1)
			statusLabel.TextXAlignment = Enum.TextXAlignment.Left
			pixelGrid.Visible = false
		else
			header.Size = UDim2.new(1, 0, 0, Theme.Size.HeaderHeight)
			wordmark.AnchorPoint = Vector2.new(0, 0.5)
			wordmark.Position = UDim2.fromScale(0, 0.5)
			statusLabel.AnchorPoint = Vector2.new(1, 0.5)
			statusLabel.Position = UDim2.fromScale(1, 0.5)
			statusLabel.TextXAlignment = Enum.TextXAlignment.Right
			pixelGrid.Visible = true
		end

		if isCompact then
			serverLayout.FillDirection = Enum.FillDirection.Vertical
			serverLayout.VerticalAlignment = Enum.VerticalAlignment.Top
			ipFlex.FlexMode = Enum.UIFlexMode.None
			ipField.frame.Size = UDim2.new(1, 0, 0, Theme.Size.FieldHeight)
			portField.frame.Size = UDim2.new(1, 0, 0, Theme.Size.FieldHeight)
			suffixLabel.Visible = currentStatus == "connected"
		else
			serverLayout.FillDirection = Enum.FillDirection.Horizontal
			serverLayout.VerticalAlignment = Enum.VerticalAlignment.Center
			ipFlex.FlexMode = Enum.UIFlexMode.Fill
			ipField.frame.Size = UDim2.new(0, 0, 0, Theme.Size.FieldHeight)
			portField.frame.Size = UDim2.fromOffset(Theme.Size.PortFieldWidth, Theme.Size.FieldHeight)
			suffixLabel.Visible = true
		end
	end

	local resizeConn = root:GetPropertyChangedSignal("AbsoluteSize"):Connect(applyResponsiveLayout)

	actionButton.MouseEnter:Connect(function()
		hovering = true
		applyButtonColors()
	end)

	actionButton.MouseLeave:Connect(function()
		hovering = false
		applyButtonColors()
	end)

	actionButton.Activated:Connect(function()
		if currentStatus == "connected" or currentStatus == "connecting" then
			actions.onDisconnect()
		else
			actions.onConnect()
		end
	end)

	local function render(state: ViewState)
		lastState = state
		currentStatus = state.status
		ipField.setValue(state.host)
		portField.setValue(tostring(state.port))

		local editable = state.status ~= "connected" and state.status ~= "connecting"
		ipField.setEditable(editable)
		portField.setEditable(editable)

		local sync = if state.status == "connected" and state.server then state.server.sync else nil
		syncLabel.Visible = sync ~= nil
		if sync then
			local tool = if sync.tool == "rojo" then "Rojo" else "Argon"
			syncLabel.Text = string.format("%s  localhost:%d", tool, sync.port)
		end

		if state.status == "connected" then
			instructionRow.Visible = true
			errorLabel.Visible = false
			statusLabel.Text = "Connected"
			statusLabel.TextColor3 = Theme.Colors.StatusConnected
			buttonLabel.Text = "Disconnect"

			local projectName = if state.server and state.server.project
				then state.server.project
				else (state.identity.project or "rogrid")
			local pillText = if state.identity.place
				then string.format("%s · %s", projectName, state.identity.place)
				else projectName

			prefixLabel.Visible = false
			commandLabel.Text = pillText
			if state.server and state.server.compileStatus == "error" then
				suffixLabel.Text = string.format("%d error(s)", state.server.errorCount)
				suffixLabel.TextColor3 = Theme.Colors.StatusDisconnected
			elseif state.server and state.server.compileStatus == "ok" then
				suffixLabel.Text = "ready"
				suffixLabel.TextColor3 = Theme.Colors.StatusConnected
			else
				suffixLabel.Text = "synced"
				suffixLabel.TextColor3 = Theme.Colors.TextSecondary
			end
		elseif state.status == "connecting" then
			instructionRow.Visible = true
			errorLabel.Visible = false
			statusLabel.Text = "Connecting..."
			statusLabel.TextColor3 = Theme.Colors.StatusConnecting
			buttonLabel.Text = "Cancel"

			prefixLabel.Visible = true
			prefixLabel.Text = "Run"
			commandLabel.Text = "rogrid dev"
			suffixLabel.Text = "in your terminal"
			suffixLabel.TextColor3 = Theme.Colors.TextSecondary
		elseif state.status == "error" and state.lastError and state.lastError ~= "" then
			instructionRow.Visible = false
			errorLabel.Visible = true
			errorLabel.Text = state.lastError
			statusLabel.Text = "Rejected"
			statusLabel.TextColor3 = Theme.Colors.StatusDisconnected
			buttonLabel.Text = "Connect"
		else
			instructionRow.Visible = true
			errorLabel.Visible = false
			statusLabel.Text = "Disconnected"
			statusLabel.TextColor3 = Theme.Colors.StatusDisconnected
			buttonLabel.Text = "Connect"

			prefixLabel.Visible = true
			prefixLabel.Text = "Run"
			commandLabel.Text = "rogrid dev"
			suffixLabel.Text = "in your terminal"
			suffixLabel.TextColor3 = Theme.Colors.TextSecondary
		end

		applyResponsiveLayout()
		applyButtonColors()
	end

	local function destroy()
		resizeConn:Disconnect()
		root:Destroy()
	end

	return {
		render = render,
		destroy = destroy,
	}
end

return Widget
