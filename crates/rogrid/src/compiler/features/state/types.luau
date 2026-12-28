--!strict
-- Rebuild inferred tables to seal their shape, including nested array and map values.
export type function Seal(ty: type): type
	local seen: { [type]: type } = {}
	local function seal(t: type): type
		if seen[t] then
			return seen[t]
		end
		if t:is("union") then
			local members = {}
			for _, member in t:components() do
				table.insert(members, seal(member))
			end
			return types.unionof(table.unpack(members))
		end
		if not t:is("table") then
			return t
		end
		local result = types.newtable()
		seen[t] = result
		local indexer = t:indexer()
		if indexer then
			result:setindexer(indexer.index, seal(indexer.readresult))
		end
		for name, prop in t:properties() do
			if prop.read then
				result:setproperty(name, seal(prop.read))
			end
		end
		return result
	end
	return seal(ty)
end

export type function PlayerMap(keyTy: type, valTy: type): type
	local result = types.newtable()
	result:setindexer(keyTy, Seal(valTy))
	return result
end

export type function DictMap(ty: type): type
	local idx = ty:indexer()
	if not idx then
		error("State.dict needs a dictionary type")
	end
	local result = types.newtable()
	result:setindexer(idx.index, types.unionof(Seal(idx.readresult), types.singleton(nil)))
	return result
end

export type StateOptions = { read __PUBLIC__: boolean? }
export type ViewerTarget = Player | { Player }
export type DictKey = string | number | Team
type ChangeVisibility = ((unknown, ViewerTarget) -> ()) & ((unknown, DictKey, ViewerTarget) -> ())
type ListViewers = ((unknown) -> { Player }) & ((unknown, DictKey) -> { Player })
