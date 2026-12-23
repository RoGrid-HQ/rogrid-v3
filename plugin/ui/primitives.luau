--!strict

local Theme = require("./theme")

export type ServerFieldHandle = {
	frame: Frame,
	input: TextBox,
	setValue: (text: string) -> (),
	setEditable: (editable: boolean) -> (),
}

local Primitives = {}

function Primitives.addCorner(parent: GuiObject, radius: number): UICorner
	local corner = Instance.new("UICorner")
	corner.CornerRadius = UDim.new(0, radius)
	corner.Parent = parent
	return corner
end

function Primitives.addStroke(parent: GuiObject, color: Color3?): UIStroke
	local stroke = Instance.new("UIStroke")
	stroke.Color = color or Theme.Colors.InputBorder
	stroke.Thickness = Theme.Size.StrokeThickness
	stroke.ApplyStrokeMode = Enum.ApplyStrokeMode.Border
	stroke.Parent = parent
	return stroke
end

function Primitives.addPadding(parent: GuiObject, top: number, right: number, bottom: number, left: number): UIPadding
	local padding = Instance.new("UIPadding")
	padding.PaddingTop = UDim.new(0, top)
	padding.PaddingRight = UDim.new(0, right)
	padding.PaddingBottom = UDim.new(0, bottom)
	padding.PaddingLeft = UDim.new(0, left)
	padding.Parent = parent
	return padding
end

function Primitives.createInlineLabel(
	parent: Instance,
	text: string,
	size: number,
	color: Color3,
	font: Font
): TextLabel
	local label = Instance.new("TextLabel")
	label.BackgroundTransparency = 1
	label.AutomaticSize = Enum.AutomaticSize.XY
	label.Size = UDim2.fromOffset(0, 0)
	label.Text = text
	label.TextSize = size
	label.TextColor3 = color
	label.FontFace = font
	label.TextXAlignment = Enum.TextXAlignment.Left
	label.TextYAlignment = Enum.TextYAlignment.Center
	label.Parent = parent
	return label
end

function Primitives.createServerField(
	parent: Instance,
	name: string,
	labelText: string,
	placeholder: string,
	textColor: Color3,
	onCommit: (text: string) -> ()
): ServerFieldHandle
	local frame = Instance.new("Frame")
	frame.Name = name
	frame.Size = UDim2.new(0, 0, 0, Theme.Size.FieldHeight)
	frame.BackgroundColor3 = Theme.Colors.InputBackground
	frame.BorderSizePixel = 0
	frame.ClipsDescendants = true
	frame.Parent = parent

	Primitives.addCorner(frame, Theme.Radius.Field)
	local stroke = Primitives.addStroke(frame, Theme.Colors.InputBorder)
	Primitives.addPadding(frame, 0, Theme.Spacing.FieldPadX, 0, Theme.Spacing.FieldPadX)

	local row = Instance.new("UIListLayout")
	row.FillDirection = Enum.FillDirection.Horizontal
	row.VerticalAlignment = Enum.VerticalAlignment.Center
	row.SortOrder = Enum.SortOrder.LayoutOrder
	row.Padding = UDim.new(0, Theme.Spacing.FieldInnerGap)
	row.Parent = frame

	local fieldLabel = Primitives.createInlineLabel(
		frame,
		labelText,
		Theme.TextSize.FieldLabel,
		Theme.Colors.TextLabel,
		Theme.Font.Medium
	)
	fieldLabel.LayoutOrder = 1

	local input = Instance.new("TextBox")
	input.Name = "Input"
	input.LayoutOrder = 2
	input.BackgroundTransparency = 1
	input.BorderSizePixel = 0
	input.Size = UDim2.new(0, 0, 1, 0)
	input.ClearTextOnFocus = false
	input.Text = ""
	input.PlaceholderText = placeholder
	input.PlaceholderColor3 = Theme.Colors.TextSecondary
	input.TextColor3 = textColor
	input.TextSize = Theme.TextSize.FieldValue
	input.FontFace = Theme.Font.Regular
	input.TextXAlignment = Enum.TextXAlignment.Left
	input.TextYAlignment = Enum.TextYAlignment.Center
	input.TextTruncate = Enum.TextTruncate.AtEnd
	input.Parent = frame

	local flex = Instance.new("UIFlexItem")
	flex.FlexMode = Enum.UIFlexMode.Fill
	flex.Parent = input

	input.Focused:Connect(function()
		stroke.Color = Theme.Colors.InputBorderFocused
	end)

	input.FocusLost:Connect(function()
		stroke.Color = Theme.Colors.InputBorder
		onCommit(input.Text)
	end)

	local function setValue(text: string)
		if not input:IsFocused() and input.Text ~= text then
			input.Text = text
		end
	end

	local function setEditable(editable: boolean)
		input.TextEditable = editable
		input.Active = editable
	end

	return {
		frame = frame,
		input = input,
		setValue = setValue,
		setEditable = setEditable,
	}
end

return Primitives
