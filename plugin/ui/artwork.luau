--!strict

local Theme = require("./theme")

type RectSpec = { x: number, y: number, w: number, h: number, accent: boolean? }
type DotGroup = { size: number, color: Color3, points: { { number } } }

local WORDMARK_RECTS: { RectSpec } = {
	-- R (white body)
	{ x = 0, y = 1, w = 5, h = 20 },
	{ x = 5, y = 1, w = 12, h = 5 },
	{ x = 16, y = 5, w = 5, h = 8 },
	{ x = 5, y = 10, w = 8, h = 4 },
	-- R (blue leg)
	{ x = 12, y = 13, w = 5, h = 4, accent = true },
	{ x = 12, y = 17, w = 9, h = 1, accent = true },
	{ x = 15, y = 18, w = 6, h = 3, accent = true },
	-- o
	{ x = 27, y = 6, w = 10, h = 3 },
	{ x = 24, y = 9, w = 16, h = 1 },
	{ x = 24, y = 10, w = 5, h = 7 },
	{ x = 35, y = 10, w = 5, h = 7 },
	{ x = 24, y = 17, w = 16, h = 1 },
	{ x = 27, y = 18, w = 10, h = 3 },
	-- G
	{ x = 47, y = 1, w = 12, h = 4 },
	{ x = 43, y = 5, w = 20, h = 1 },
	{ x = 43, y = 6, w = 5, h = 11 },
	{ x = 58, y = 6, w = 5, h = 2 },
	{ x = 53, y = 10, w = 10, h = 4 },
	{ x = 58, y = 14, w = 5, h = 2 },
	{ x = 43, y = 16, w = 20, h = 1 },
	{ x = 47, y = 17, w = 16, h = 4 },
	-- r
	{ x = 66, y = 6, w = 5, h = 15 },
	{ x = 74, y = 6, w = 4, h = 5 },
	{ x = 71, y = 9, w = 3, h = 4 },
	-- i (blue dot + white stem)
	{ x = 81, y = 1, w = 5, h = 4, accent = true },
	{ x = 81, y = 7, w = 5, h = 14 },
	-- d
	{ x = 100, y = 1, w = 5, h = 20 },
	{ x = 92, y = 6, w = 8, h = 3 },
	{ x = 89, y = 9, w = 11, h = 1 },
	{ x = 89, y = 10, w = 5, h = 7 },
	{ x = 89, y = 17, w = 11, h = 1 },
	{ x = 92, y = 18, w = 8, h = 3 },
}

local PIXEL_GRID_GROUPS: { DotGroup } = {
	{
		size = 2,
		color = Theme.Colors.GridShade1,
		points = {
			{ 3, 3 },
			{ 11, 11 }, { 19, 11 }, { 27, 11 },
			{ 19, 19 }, { 27, 19 }, { 35, 19 }, { 43, 19 },
			{ 35, 27 }, { 43, 27 }, { 51, 27 }, { 59, 27 }, { 67, 27 },
			{ 59, 35 }, { 67, 35 }, { 75, 35 }, { 83, 35 }, { 91, 35 }, { 99, 35 },
			{ 123, 43 }, { 131, 43 }, { 139, 43 }, { 147, 43 }, { 155, 43 }, { 163, 43 }, { 171, 43 },
			{ 163, 51 }, { 171, 51 },
		},
	},
	{
		size = 2,
		color = Theme.Colors.GridShade2,
		points = {
			{ 11, 3 }, { 19, 3 }, { 27, 3 }, { 35, 3 }, { 43, 3 },
			{ 35, 11 }, { 43, 11 }, { 51, 11 }, { 59, 11 }, { 67, 11 }, { 75, 11 },
			{ 83, 11 }, { 91, 11 }, { 99, 11 }, { 107, 11 }, { 115, 11 }, { 123, 11 },
			{ 131, 11 }, { 139, 11 }, { 147, 11 }, { 155, 11 }, { 163, 11 },
			{ 59, 19 }, { 67, 19 },
			{ 107, 35 }, { 115, 35 }, { 123, 35 }, { 131, 35 }, { 139, 35 }, { 147, 35 }, { 163, 35 },
		},
	},
	{
		size = 2,
		color = Theme.Colors.GridShade3,
		points = {
			{ 51, 3 }, { 59, 3 }, { 67, 3 }, { 75, 3 }, { 171, 35 },
		},
	},
	{
		size = 2,
		color = Theme.Colors.GridShade4,
		points = {
			{ 83, 3 }, { 91, 3 }, { 99, 3 }, { 107, 3 }, { 115, 3 }, { 171, 27 },
		},
	},
	{
		size = 2,
		color = Theme.Colors.GridShade5,
		points = {
			{ 131, 3 }, { 139, 3 }, { 147, 3 }, { 155, 3 }, { 163, 3 }, { 171, 3 },
			{ 171, 11 }, { 171, 19 },
		},
	},
	{
		size = 3,
		color = Theme.Colors.Accent,
		points = {
			{ 123, 3 }, { 51, 19 }, { 155, 35 },
		},
	},
}

local Artwork = {}

local function addRoundedSegment(
	parent: Instance,
	x1: number,
	y1: number,
	x2: number,
	y2: number,
	thickness: number,
	color: Color3
): Frame
	local dx = x2 - x1
	local dy = y2 - y1
	local length = math.sqrt(dx * dx + dy * dy) + thickness
	local midX = (x1 + x2) * 0.5
	local midY = (y1 + y2) * 0.5
	local angle = math.deg(math.atan2(dy, dx))

	local seg = Instance.new("Frame")
	seg.AnchorPoint = Vector2.new(0.5, 0.5)
	seg.Position = UDim2.fromOffset(math.round(midX), math.round(midY))
	seg.Size = UDim2.fromOffset(math.round(length), thickness)
	seg.Rotation = angle
	seg.BackgroundColor3 = color
	seg.BorderSizePixel = 0
	seg.Parent = parent

	local corner = Instance.new("UICorner")
	corner.CornerRadius = UDim.new(1, 0)
	corner.Parent = seg
	return seg
end

function Artwork.createWordmark(parent: Instance): Frame
	local container = Instance.new("Frame")
	container.Name = "Wordmark"
	container.Size = UDim2.fromOffset(Theme.Size.WordmarkWidth, Theme.Size.WordmarkHeight)
	container.BackgroundTransparency = 1
	container.BorderSizePixel = 0
	container.Parent = parent

	for _, rect in WORDMARK_RECTS do
		local px = Instance.new("Frame")
		px.Position = UDim2.fromOffset(rect.x, rect.y)
		px.Size = UDim2.fromOffset(rect.w, rect.h)
		px.BackgroundColor3 = if rect.accent then Theme.Colors.Accent else Theme.Colors.Wordmark
		px.BorderSizePixel = 0
		px.Parent = container
	end

	return container
end

function Artwork.createPixelGrid(parent: Instance): Frame
	local grid = Instance.new("Frame")
	grid.Name = "PixelGrid"
	grid.AnchorPoint = Vector2.new(1, 0)
	grid.Position = UDim2.fromScale(1, 0)
	grid.Size = UDim2.fromOffset(Theme.Size.GridWidth, Theme.Size.GridHeight)
	grid.BackgroundTransparency = 1
	grid.BorderSizePixel = 0
	grid.ZIndex = 1
	grid.Parent = parent

	for _, group in PIXEL_GRID_GROUPS do
		for _, pt in group.points do
			local dot = Instance.new("Frame")
			dot.Position = UDim2.fromOffset(pt[1], pt[2])
			dot.Size = UDim2.fromOffset(group.size, group.size)
			dot.BackgroundColor3 = group.color
			dot.BorderSizePixel = 0
			dot.ZIndex = 1
			dot.Parent = grid
		end
	end

	return grid
end

function Artwork.createTerminalIcon(parent: Instance, color: Color3): Frame
	local icon = Instance.new("Frame")
	icon.Name = "TerminalIcon"
	icon.Size = UDim2.fromOffset(Theme.Size.TerminalIcon, Theme.Size.TerminalIcon)
	icon.BackgroundTransparency = 1
	icon.BorderSizePixel = 0
	icon.Parent = parent

	local t = Theme.Size.IconStrokeWidth
	-- M1.5 3.5 L6 8 L1.5 12.5 M8 12.5 H14.5
	addRoundedSegment(icon, 2, 4, 6, 8, t, color)
	addRoundedSegment(icon, 6, 8, 2, 12, t, color)
	addRoundedSegment(icon, 8, 12, 14, 12, t, color)
	return icon
end

function Artwork.createEnterIcon(parent: Instance, color: Color3): (Frame, (Color3) -> ())
	local icon = Instance.new("Frame")
	icon.Name = "EnterIcon"
	icon.Size = UDim2.fromOffset(Theme.Size.EnterIcon, Theme.Size.EnterIcon)
	icon.BackgroundTransparency = 1
	icon.BorderSizePixel = 0
	icon.Parent = parent

	local t = Theme.Size.IconStrokeWidth
	-- M13.5 3 V10 H2.5 M6 6.5 L2.5 10 L6 13.5 (15x15)
	local segments = {
		addRoundedSegment(icon, 12.5, 3, 12.5, 9.5, t, color),
		addRoundedSegment(icon, 12.5, 9.5, 2.5, 9.5, t, color),
		addRoundedSegment(icon, 6, 6, 2.5, 9.5, t, color),
		addRoundedSegment(icon, 2.5, 9.5, 6, 13, t, color),
	}

	local function setColor(nextColor: Color3)
		for _, seg in segments do
			seg.BackgroundColor3 = nextColor
		end
	end

	return icon, setColor
end

return Artwork
