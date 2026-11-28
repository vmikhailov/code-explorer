using Microsoft.Data.Sqlite;

namespace CodeExplorer.Core.Database;

internal sealed class SqliteReadConnectionPool : IDisposable, IAsyncDisposable
{
    private const int MinPoolSize = 4;
    private const int MaxPoolSizeCap = 16;
    private const long MmapSize64Bit = 2147483648L;
    private const long MmapSize32Bit = 268435456L;
    private const string MemorySource = ":memory:";
    private const string MemoryModeToken = "Mode=Memory";

    private readonly string? _filePath;
    private readonly int _maxPoolSize;
    private readonly object _sync = new();
    private readonly Stack<SqliteConnection> _idle = new();
    private int _activeReaders;
    private bool _paused;
    private bool _disposed;
    private TaskCompletionSource? _zeroActiveTcs;

    internal readonly struct ReadLease(SqliteReadConnectionPool pool, SqliteConnection connection) : IDisposable
    {
        public SqliteConnection Connection => connection;

        public void Dispose() => pool.Return(connection);
    }

    public SqliteReadConnectionPool(string? dbFilePath)
    {
        if (!string.IsNullOrWhiteSpace(dbFilePath) &&
            !dbFilePath.Equals(MemorySource, StringComparison.OrdinalIgnoreCase) &&
            !dbFilePath.Contains(MemoryModeToken, StringComparison.OrdinalIgnoreCase))
        {
            _filePath = dbFilePath;
        }

        _maxPoolSize = Math.Clamp(Environment.ProcessorCount, MinPoolSize, MaxPoolSizeCap);
    }

    public bool TryRent(out ReadLease lease)
    {
        if (_filePath == null)
        {
            lease = default;
            return false;
        }

        SqliteConnection? cached;
        lock (_sync)
        {
            if (_paused || _disposed)
            {
                lease = default;
                return false;
            }

            _activeReaders++;
            _idle.TryPop(out cached);
        }

        if (cached != null)
        {
            lease = new ReadLease(this, cached);
            return true;
        }

        if (!File.Exists(_filePath))
        {
            DecrementActive();
            lease = default;
            return false;
        }

        SqliteConnection? created = null;
        try
        {
            created = OpenReadOnlyConnection(_filePath);
            lease = new ReadLease(this, created);
            return true;
        }
        catch
        {
            CloseQuietly(created);
            DecrementActive();
            lease = default;
            return false;
        }
    }

    private void Return(SqliteConnection connection)
    {
        var shouldClose = true;
        TaskCompletionSource? toSignal = null;

        lock (_sync)
        {
            _activeReaders--;
            if (!_paused && !_disposed && _idle.Count < _maxPoolSize)
            {
                _idle.Push(connection);
                shouldClose = false;
            }

            if (_activeReaders == 0)
            {
                toSignal = _zeroActiveTcs;
                _zeroActiveTcs = null;
            }
        }

        if (shouldClose)
        {
            CloseQuietly(connection);
        }

        toSignal?.TrySetResult();
    }

    private void DecrementActive()
    {
        TaskCompletionSource? toSignal = null;
        lock (_sync)
        {
            _activeReaders--;
            if (_activeReaders == 0)
            {
                toSignal = _zeroActiveTcs;
                _zeroActiveTcs = null;
            }
        }

        toSignal?.TrySetResult();
    }

    public async ValueTask PauseAndDrainAsync(CancellationToken ct = default)
    {
        List<SqliteConnection>? toClose = null;
        Task? waitTask = null;

        lock (_sync)
        {
            _paused = true;
            if (_idle.Count > 0)
            {
                toClose = [.. _idle];
                _idle.Clear();
            }

            if (_activeReaders > 0)
            {
                _zeroActiveTcs ??= new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
                waitTask = _zeroActiveTcs.Task;
            }
        }

        CloseAllQuietly(toClose);
        if (waitTask != null)
        {
            await waitTask.WaitAsync(ct);
        }
    }

    public void DrainIdle()
    {
        List<SqliteConnection>? toClose = null;
        lock (_sync)
        {
            if (_idle.Count > 0)
            {
                toClose = [.. _idle];
                _idle.Clear();
            }
        }

        CloseAllQuietly(toClose);
    }

    public void Resume()
    {
        lock (_sync)
        {
            if (!_disposed)
            {
                _paused = false;
            }
        }
    }

    public async ValueTask DisposeAsync()
    {
        List<SqliteConnection>? toClose = null;
        Task? waitTask = null;

        lock (_sync)
        {
            if (_disposed) return;
            _disposed = true;
            _paused = true;
            if (_idle.Count > 0)
            {
                toClose = [.. _idle];
                _idle.Clear();
            }

            if (_activeReaders > 0)
            {
                _zeroActiveTcs ??= new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
                waitTask = _zeroActiveTcs.Task;
            }
        }

        CloseAllQuietly(toClose);
        if (waitTask != null)
        {
            await waitTask;
        }
    }

    public void Dispose()
    {
        List<SqliteConnection>? toClose = null;
        lock (_sync)
        {
            if (_disposed) return;
            _disposed = true;
            _paused = true;
            if (_idle.Count > 0)
            {
                toClose = [.. _idle];
                _idle.Clear();
            }
        }

        CloseAllQuietly(toClose);
    }

    private static SqliteConnection OpenReadOnlyConnection(string filePath)
    {
        var conn = new SqliteConnection($"Data Source={filePath};Mode=ReadOnly;Pooling=False");
        conn.Open();

        var mmapSize = Environment.Is64BitProcess ? MmapSize64Bit : MmapSize32Bit;
        using var cmd = conn.CreateCommand();
        cmd.CommandText = $"""
                           PRAGMA query_only = ON;
                           PRAGMA busy_timeout = 5000;
                           PRAGMA cache_size = -64000;
                           PRAGMA temp_store = MEMORY;
                           PRAGMA mmap_size = {mmapSize};
                           """;
        cmd.ExecuteNonQuery();
        SqliteCypherFunctions.Register(conn);
        return conn;
    }

    private static void CloseAllQuietly(List<SqliteConnection>? connections)
    {
        if (connections == null) return;
        for (var i = 0; i < connections.Count; i++)
        {
            CloseQuietly(connections[i]);
        }
    }

    private static void CloseQuietly(SqliteConnection? conn)
    {
        if (conn == null) return;
        try
        {
            conn.Close();
            conn.Dispose();
        }
        catch
        {
            // Ignore close errors during disposal
        }
    }
}
