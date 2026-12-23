--!strict

local ROBOTO_MONO_FAMILY = "rbxasset://fonts/families/RobotoMono.json"

local Theme = {
	Colors = {
		Canvas = Color3.fromRGB(19, 21, 25), -- #131519
		Wordmark = Color3.fromRGB(242, 243, 245), -- #F2F3F5
		TextPrimary = Color3.fromRGB(242, 243, 245), -- #F2F3F5
		TextSecondary = Color3.fromRGB(171, 180, 196), -- #ABB4C4
		TextLabel = Color3.fromRGB(150, 162, 182), -- #96A2B6
		InputBackground = Color3.fromRGB(26, 29, 35), -- #1A1D23
		InputBorder = Color3.fromRGB(66, 69, 78), -- #42454E
		InputBorderFocused = Color3.fromRGB(125, 168, 255), -- #7DA8FF
		CommandBackground = Color3.fromRGB(27, 45, 75), -- #1B2D4B
		CommandText = Color3.fromRGB(167, 198, 255), -- #A7C6FF
		Accent = Color3.fromRGB(125, 168, 255), -- #7DA8FF
		AccentHover = Color3.fromRGB(145, 182, 255),
		ButtonTextDark = Color3.fromRGB(19, 21, 25), -- #131519
		StatusDisconnected = Color3.fromRGB(255, 137, 148), -- #FF8994
		StatusConnected = Color3.fromRGB(92, 224, 160),
		StatusConnecting = Color3.fromRGB(245, 196, 105),
		GridShade1 = Color3.fromRGB(32, 38, 50), -- #202632
		GridShade2 = Color3.fromRGB(38, 47, 64), -- #262F40
		GridShade3 = Color3.fromRGB(48, 60, 82), -- #303C52
		GridShade4 = Color3.fromRGB(57, 74, 103), -- #394A67
		GridShade5 = Color3.fromRGB(72, 95, 132), -- #485F84
	},

	Spacing = {
		RootPadding = 12,
		RowGap = 10,
		InstructionGap = 6,
		CommandPadX = 6,
		FieldRowGap = 8,
		FieldPadX = 9,
		FieldInnerGap = 8,
		ButtonContentGap = 10,
	},

	Radius = {
		Command = 4,
		Field = 6,
		Button = 6,
	},

	Size = {
		CardHeight = 166,
		CompactWidthBreakpoint = 296,
		NarrowHeaderBreakpoint = 228,
		HeaderHeight = 22,
		HeaderStackedHeight = 42,
		WordmarkWidth = 105,
		WordmarkHeight = 22,
		GridWidth = 176,
		GridHeight = 56,
		InstructionHeight = 22,
		TerminalIcon = 16,
		EnterIcon = 15,
		FieldHeight = 34,
		PortFieldWidth = 102,
		ButtonHeight = 34,
		StrokeThickness = 1,
		IconStrokeWidth = 2,
	},

	TextSize = {
		Status = 12,
		FieldLabel = 12,
		Instruction = 13,
		FieldValue = 14,
		Button = 14,
	},

	Font = {
		Regular = Font.new(ROBOTO_MONO_FAMILY, Enum.FontWeight.Regular),
		Medium = Font.new(ROBOTO_MONO_FAMILY, Enum.FontWeight.Medium),
		SemiBold = Font.new(ROBOTO_MONO_FAMILY, Enum.FontWeight.SemiBold),
	},
}

return table.freeze(Theme)
