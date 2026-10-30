using System.Text.Json;
using FocusPocus;

var directory = Path.Combine(Path.GetTempPath(), "FocusPocus-ManagedTests-" + Guid.NewGuid().ToString("N"));
Directory.CreateDirectory(directory);
Environment.SetEnvironmentVariable("FOCUSPOCUS_DATA_DIR", directory);
var path = Path.Combine(directory, "settings.json");
void Check(bool condition, string message) { if (!condition) throw new Exception(message); }

using var first = new SettingsService();
using var second = new SettingsService();
File.WriteAllText(path, """{"FutureSetting":42,"SpotDiameter":660,"ClicksEnabled":false}""");
var a = first.Load();
var b = second.Load();
a.SpotDiameter = 300;
first.Save(a);
b.ClicksEnabled = true;
var merged = second.Save(b);
Check(merged.SpotDiameter == 300 && merged.ClicksEnabled, "Concurrent edits were lost.");
Check(merged.Extra!["FutureSetting"].GetInt32() == 42, "Unknown JSON properties were lost.");

var changed = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
first.Changed += () => changed.TrySetResult();
var temporary = path + ".external.tmp";
File.WriteAllText(temporary, """{"SpotDiameter":400,"ClicksEnabled":true,"FutureSetting":42}""");
File.Move(temporary, path, true);
await changed.Task.WaitAsync(TimeSpan.FromSeconds(5));
Check(first.Load().SpotDiameter == 400, "The watcher did not observe an atomic replacement.");

File.WriteAllText(path, "invalid JSON — preserve this file");
try { first.Save(new AppSettings()); throw new Exception("An invalid configuration was overwritten."); }
catch (JsonException) { }
Check(File.ReadAllText(path) == "invalid JSON — preserve this file", "Invalid settings were not preserved.");
Check(Directory.GetFiles(directory, "*.tmp").Length == 0, "Temporary settings files leaked.");
first.Dispose();
second.Dispose();
Directory.Delete(directory, recursive: true);
Console.WriteLine("Passed: concurrent edits, unknown JSON properties, file notifications, and corrupt-file preservation.");
