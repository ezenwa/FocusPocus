using System.Text.Json;
using System.Text.Json.Nodes;

namespace FocusPocus;

public sealed class SettingsService : IDisposable
{
    private static readonly JsonSerializerOptions Options = new() { WriteIndented = true };
    private readonly string _path;
    private readonly FileSystemWatcher _watcher;
    private readonly Mutex _mutex = new(false, @"Local\FocusPocus.Settings.v2");
    private JsonObject _baseline = new();
    public event Action? Changed;

    public SettingsService()
    {
        var directory = Environment.GetEnvironmentVariable("FOCUSPOCUS_DATA_DIR")
            ?? Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "FocusPocus");
        Directory.CreateDirectory(directory);
        _path = Path.Combine(directory, "settings.json");
        _watcher = new FileSystemWatcher(directory, "settings.json")
        {
            NotifyFilter = NotifyFilters.FileName | NotifyFilters.LastWrite,
            EnableRaisingEvents = true
        };
        _watcher.Changed += (_, _) => Changed?.Invoke();
        _watcher.Created += (_, _) => Changed?.Invoke();
        _watcher.Renamed += (_, _) => Changed?.Invoke();
    }

    public AppSettings Load()
    {
        var settings = File.Exists(_path)
            ? JsonSerializer.Deserialize<AppSettings>(File.ReadAllText(_path), Options)
                ?? throw new JsonException("Settings must contain a JSON object.")
            : new AppSettings();
        _baseline = JsonSerializer.SerializeToNode(settings, Options)!.AsObject();
        return settings;
    }

    public AppSettings Save(AppSettings settings)
    {
        var acquired = false;
        var temporary = _path + $".{Environment.ProcessId}.{Guid.NewGuid():N}.tmp";
        try
        {
            try { acquired = _mutex.WaitOne(TimeSpan.FromSeconds(5)); }
            catch (AbandonedMutexException) { acquired = true; }
            if (!acquired) throw new IOException("Timed out waiting for the FocusPocus settings lock.");
            var document = File.Exists(_path)
                ? JsonNode.Parse(File.ReadAllText(_path))?.AsObject()
                    ?? throw new JsonException("Settings must contain a JSON object.")
                : JsonSerializer.SerializeToNode(new AppSettings(), Options)!.AsObject();
            var current = JsonSerializer.SerializeToNode(settings, Options)!.AsObject();
            foreach (var pair in current)
                if (!JsonNode.DeepEquals(pair.Value, _baseline[pair.Key]))
                    document[pair.Key] = pair.Value?.DeepClone();
            var merged = document.Deserialize<AppSettings>(Options)!;
            File.WriteAllText(temporary, document.ToJsonString(Options));
            File.Move(temporary, _path, true);
            _baseline = JsonSerializer.SerializeToNode(merged, Options)!.AsObject();
            return merged;
        }
        finally
        {
            if (File.Exists(temporary)) File.Delete(temporary);
            if (acquired) _mutex.ReleaseMutex();
        }
    }

    public void Dispose() { _watcher.Dispose(); _mutex.Dispose(); }
}
