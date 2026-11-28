namespace CodeExplorer.Core.Analysis;

internal sealed class BoundedViewCache<TValue>(int maxEntries)
{
    private readonly object _gate = new();
    private readonly Dictionary<string, LinkedListNode<(string Key, TValue Value)>> _map = new(StringComparer.Ordinal);
    private readonly LinkedList<(string Key, TValue Value)> _lru = new();

    public bool TryGetValue(string key, out TValue value)
    {
        lock (_gate)
        {
            if (_map.TryGetValue(key, out var node))
            {
                _lru.Remove(node);
                _lru.AddFirst(node);
                value = node.Value.Value;
                return true;
            }
        }
        value = default!;
        return false;
    }

    public void Set(string key, TValue value)
    {
        lock (_gate)
        {
            if (_map.TryGetValue(key, out var existing))
            {
                _lru.Remove(existing);
            }
            else if (_map.Count >= maxEntries && _lru.Last != null)
            {
                var oldest = _lru.Last;
                _lru.RemoveLast();
                _map.Remove(oldest.Value.Key);
            }

            var added = _lru.AddFirst((key, value));
            _map[key] = added;
        }
    }

    public void Clear()
    {
        lock (_gate)
        {
            _map.Clear();
            _lru.Clear();
        }
    }

    public void RemoveByPrefix(string prefix)
    {
        lock (_gate)
        {
            var node = _lru.First;
            while (node != null)
            {
                var next = node.Next;
                if (node.Value.Key.StartWithIC(prefix))
                {
                    _lru.Remove(node);
                    _map.Remove(node.Value.Key);
                }
                node = next;
            }
        }
    }
}
