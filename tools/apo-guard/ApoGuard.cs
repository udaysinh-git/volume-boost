// Keeps Equalizer APO attached to the devices chosen in its Device Selector.
// Other audio software (Nahimic, driver reinstalls) can rewrite a device's effect
// slots and drop Equalizer APO. This watches the registry and puts it back.
// Runs elevated from a scheduled task. Log: C:\ProgramData\VolumeBoost\apo-guard.log
using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.AccessControl;
using System.ServiceProcess;
using System.Threading;
using Microsoft.Win32;

static class ApoGuard
{
    const string Render = @"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Render";
    const string Children = @"SOFTWARE\EqualizerAPO\Child APOs";
    const string Fx = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},";
    const string PreMix = "{EACD2258-FCAC-4FF4-B36D-419E924A6D79}";
    const string PostMix = "{EC1CC9CE-FAED-4822-828A-82A81A6F018F}";
    const string LogDir = @"C:\ProgramData\VolumeBoost";
    const int MaxRestores = 3;            // per window, so two programs cannot fight forever
    static readonly TimeSpan Window = TimeSpan.FromMinutes(10);
    static readonly List<DateTime> restores = new List<DateTime>();

    [DllImport("advapi32.dll", SetLastError = true)]
    static extern int RegNotifyChangeKeyValue(IntPtr key, bool subtree, int filter, IntPtr ev, bool async);

    static void Log(string line)
    {
        try
        {
            Directory.CreateDirectory(LogDir);
            string path = Path.Combine(LogDir, "apo-guard.log");
            if (File.Exists(path) && new FileInfo(path).Length > 200000) File.Delete(path);
            File.AppendAllText(path, DateTime.Now.ToString("yyyy-MM-dd HH:mm:ss") + " " + line + Environment.NewLine);
        }
        catch { }
    }

    static string Str(RegistryKey key, string name)
    {
        object v = key.GetValue(name);
        return v == null ? "" : v.ToString();
    }

    // Returns the names of active devices that were repaired.
    static List<string> Repair(RegistryKey hklm)
    {
        var active = new List<string>();
        using (RegistryKey children = hklm.OpenSubKey(Children))
        {
            if (children == null) return active;
            foreach (string id in children.GetSubKeyNames())
            {
                using (RegistryKey saved = children.OpenSubKey(id))
                using (RegistryKey device = hklm.OpenSubKey(Render + "\\" + id))
                {
                    if (saved == null || device == null) continue;
                    // Equalizer APO's post-mix slot: where the wrapped effect sat, else the first free one.
                    string wrapped = Str(saved, "PostMixChild");
                    int post = 0;
                    foreach (int slot in new[] { 6, 7 })
                    {
                        string was = Str(saved, Fx + slot);
                        if (post == 0 && (wrapped != "" ? was == wrapped : was == "!VALUE")) post = slot;
                    }
                    var want = new Dictionary<string, string> { { Fx + 5, PreMix } };
                    if (post != 0) want[Fx + post] = PostMix;

                    bool changed = false;
                    try
                    {
                        using (RegistryKey fx = device.OpenSubKey("FxProperties",
                            RegistryKeyPermissionCheck.ReadWriteSubTree,
                            RegistryRights.SetValue | RegistryRights.QueryValues))
                        {
                            if (fx == null) continue;
                            foreach (var pair in want)
                            {
                                string now = Str(fx, pair.Key);
                                if (string.Equals(now, pair.Value, StringComparison.OrdinalIgnoreCase)) continue;
                                fx.SetValue(pair.Key, pair.Value, RegistryValueKind.String);
                                Log("restored " + id + " slot " + pair.Key.Substring(Fx.Length) + " (was " + (now == "" ? "empty" : now) + ")");
                                changed = true;
                            }
                        }
                    }
                    catch (Exception e) { Log("cannot write " + id + ": " + e.Message); }
                    object state = device.GetValue("DeviceState");
                    if (changed && state is int && (int)state == 1) active.Add(id);
                }
            }
        }
        return active;
    }

    static void RestartAudio()
    {
        try
        {
            using (var audio = new ServiceController("Audiosrv"))
            {
                if (audio.Status != ServiceControllerStatus.Stopped)
                {
                    audio.Stop();
                    audio.WaitForStatus(ServiceControllerStatus.Stopped, TimeSpan.FromSeconds(20));
                }
                audio.Start();
                audio.WaitForStatus(ServiceControllerStatus.Running, TimeSpan.FromSeconds(20));
            }
            Log("audio service restarted");
        }
        catch (Exception e) { Log("audio restart failed: " + e.Message); }
    }

    static void Check(RegistryKey hklm)
    {
        restores.RemoveAll(t => DateTime.Now - t > Window);
        if (restores.Count >= MaxRestores) return;
        List<string> active = Repair(hklm);
        if (active.Count == 0) return;
        restores.Add(DateTime.Now);
        if (restores.Count >= MaxRestores)
            Log("restored " + MaxRestores + " times in 10 minutes: something keeps removing Equalizer APO. Pausing.");
        RestartAudio();
    }

    static int Main(string[] args)
    {
        bool once = args.Length > 0 && args[0] == "--once";
        bool first;
        using (var mutex = new Mutex(true, "Global\\VolumeBoostApoGuard", out first))
        {
            if (!first) return 0;
            using (RegistryKey hklm = RegistryKey.OpenBaseKey(RegistryHive.LocalMachine, RegistryView.Registry64))
            using (RegistryKey watch = hklm.OpenSubKey(Render))
            {
                if (watch == null) { Log("render key missing"); return 1; }
                Log("started");
                Check(hklm);
                if (once) return 0;
                while (true)
                {
                    // 4 = REG_NOTIFY_CHANGE_LAST_SET, whole subtree, blocks until a value changes.
                    int error = RegNotifyChangeKeyValue(watch.Handle.DangerousGetHandle(), true, 4, IntPtr.Zero, false);
                    if (error != 0) { Log("watch failed: " + error); Thread.Sleep(60000); }
                    Thread.Sleep(3000); // let the other writer finish
                    Check(hklm);
                }
            }
        }
    }
}
