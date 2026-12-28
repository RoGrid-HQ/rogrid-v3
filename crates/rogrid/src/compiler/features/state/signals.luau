--!strict
export type Connection = {
	read Connected: boolean,
	Disconnect: (self: Connection) -> (),
}
export type EntrySignal<K, V> = {
	__CONNECT__: (self: EntrySignal<K, V>, fn: (K, V) -> ()) -> Connection,
	__ONCE__: (self: EntrySignal<K, V>, fn: (K, V) -> ()) -> Connection,
	__WAIT__: (self: EntrySignal<K, V>) -> (K, V),
}
export type ValueSignal<T> = EntrySignal<T, T>
