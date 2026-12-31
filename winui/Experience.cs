using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using System.Text.Json;
using Windows.ApplicationModel.DataTransfer;
using Windows.System;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private Microsoft.UI.Dispatching.DispatcherQueueTimer? storageTimer;
    partial void OnPreviewClosed() => storageTimer?.Stop();

    private static string Bytes(double n)
    {
        string[] units = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
        int i = 0;
        while (n >= 1024 && i < units.Length - 1) { n /= 1024; i++; }
        return $"{n:N1} {units[i]}";
    }

    private static TextBlock Detail(string text) =>
        new() { Text = text, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true };

    private static ProgressBar Meter(string name, double value, double total)
    {
        var bar = new ProgressBar { Value = total > 0 ? Math.Clamp(100 * value / total, 0, 100) : 0 };
        AutomationProperties.SetName(bar, name);
        return bar;
    }

    private static ScrollViewer Sheet(FrameworkElement content) =>
        new() { Content = content, Padding = new(0, 0, 10, 0) };

    private static Border Summary(JsonElement device)
    {
        var panel = new StackPanel { Spacing = 6 };
        panel.Children.Add(Heading(device.GetProperty("title").GetString()!));
        panel.Children.Add(Label($"{device.GetProperty("connection")}  ·  {Bytes(device.GetProperty("size").GetDouble())}  ·  {device.GetProperty("partitions").GetArrayLength()} partitions"));
        panel.Children.Add(Detail(device.GetProperty("mounts").GetString()!));
        if (device.GetProperty("blocked").GetString() is string reason)
            panel.Children.Add(Detail($"Monitor only  ·  {reason}"));
        return Card(panel);
    }

    private void Copy(string text)
    {
        var package = new DataPackage();
        package.SetText(text);
        Clipboard.SetContent(package);
        Notify("Device details copied.");
    }

    private FrameworkElement CopyField(string label, string text)
    {
        var copy = IconButton("\uE8C8", $"Copy {label}");
        copy.Click += async (_, _) => await GuardAsync(() => { Copy(text); return Task.CompletedTask; });
        return Row(new Grid(), Detail(text), copy);
    }

    private void ShowPartitions(StackPanel panel, JsonElement device)
    {
        foreach (var part in device.GetProperty("partitions").EnumerateArray())
        {
            int number = part.GetProperty("number").GetInt32();
            var mounts = part.GetProperty("mounts").GetString();
            var block = new StackPanel { Spacing = 8 };
            block.Children.Add(Label($"Partition {number}  ·  {Bytes(part.GetProperty("size").GetDouble())}"));
            block.Children.Add(string.IsNullOrEmpty(mounts)
                ? Detail("Not mounted") : CopyField($"partition {number} mount points", mounts));
            if (part.TryGetProperty("volume", out var fs))
            {
                double total = fs.GetProperty("total").GetDouble();
                double free = fs.GetProperty("free").GetDouble();
                string label = fs.GetProperty("label").GetString()!;
                block.Children.Add(Caption($"{(label.Length == 0 ? "Unlabeled" : label)}  ·  {fs.GetProperty("format")}  ·  {Bytes(free)} free of {Bytes(total)}"));
                block.Children.Add(Meter($"Partition {number} space used", fs.GetProperty("used").GetDouble(), total));
            }
            else block.Children.Add(Detail(part.GetProperty("problem").GetString()!));
            panel.Children.Add(Card(block));
        }
        var mapping = device.GetProperty("mapping");
        var identity = new StackPanel { Spacing = 8 };
        identity.Children.Add(Caption("Disk interface"));
        identity.Children.Add(CopyField("disk interface", device.GetProperty("interface").GetString()!));
        if (mapping.ValueKind == JsonValueKind.Object)
        {
            identity.Children.Add(Caption("Disk instance"));
            identity.Children.Add(CopyField("disk instance", mapping.GetProperty("disk").GetString()!));
            identity.Children.Add(Caption("Hardware target"));
            identity.Children.Add(CopyField("hardware target", mapping.GetProperty("target").GetString()!));
        }
        panel.Children.Add(new Expander
        {
            Header = "Hardware mapping", HorizontalAlignment = HorizontalAlignment.Stretch,
            HorizontalContentAlignment = HorizontalAlignment.Stretch, Content = identity
        });
    }

    private static void ShowSamples(StackPanel panel, JsonElement report)
    {
        panel.Children.Clear();
        string Rate(string key) => report.GetProperty(key).ValueKind == JsonValueKind.Number
            ? $"{Bytes(report.GetProperty(key).GetDouble())}/s" : "—";
        var queue = report.GetProperty("queue");
        panel.Children.Add(Heading($"{report.GetProperty("phase")}  ·  Queue {(queue.ValueKind == JsonValueKind.Number ? queue.ToString() : "unknown")}"));
        panel.Children.Add(Detail(report.GetProperty("guidance").GetString()!));
        panel.Children.Add(Label($"Read {Rate("read")}  ·  Write {Rate("write")}"));
        var history = report.GetProperty("history").EnumerateArray().ToArray();
        if (history.Length == 0) return;
        double peak = history.Max(s => Math.Max(s.GetProperty("read").GetDouble(), s.GetProperty("write").GetDouble()));
        panel.Children.Add(Caption($"{history.Length} intervals  ·  Peak {Bytes(peak)}/s  ·  Newest first"));
        var chart = new Grid { ColumnSpacing = 18, RowSpacing = 8 };
        chart.ColumnDefinitions.Add(new ColumnDefinition());
        chart.ColumnDefinitions.Add(new ColumnDefinition());
        foreach (var interval in history.Reverse())
        {
            int row = chart.RowDefinitions.Count;
            chart.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            for (int column = 0; column < 2; column++)
            {
                string key = column == 0 ? "read" : "write";
                double value = interval.GetProperty(key).GetDouble();
                var meter = Meter($"Interval {row + 1} {key}, {Bytes(value)} per second", value, peak);
                var cell = new StackPanel { Spacing = 3, Children = { Caption($"{key}  {Bytes(value)}/s"), meter } };
                Grid.SetRow(cell, row);
                Grid.SetColumn(cell, column);
                chart.Children.Add(cell);
            }
        }
        panel.Children.Add(chart);
    }

    private void BuildPages()
    {
        var drives = new StackPanel { Spacing = 10 };
        var details = new StackPanel { Spacing = 10 };
        var activity = new StackPanel { Spacing = 10 };
        var results = new StackPanel { Spacing = 9 };
        var review = new StackPanel { Spacing = 10 };
        var rates = new List<TextBlock>();
        var timer = storageTimer = DispatcherQueue.CreateTimer();
        timer.Interval = TimeSpan.FromSeconds(1);
        var state = Detail("Read local disk and volume metadata to start monitoring. User files are not scanned.");
        var outcome = Detail("");
        int chosen = -1;
        ulong generation = 0, ticket = 0;
        DateTime nextInventory = default;
        JsonElement[] devices = [], readings = [];
        bool polling = false, pending = false;
        var pause = new Button { Content = "Stop monitoring", Visibility = Visibility.Collapsed };
        var reviewButton = new Button { Content = "Safely remove…", IsEnabled = false };
        var volumeStatus = Detail("");
        CanClosePreviewAsync = () =>
        {
            if (pending || polling) Notify("Wait for Windows to finish the current storage query or removal request.");
            return Task.FromResult(!pending && !polling);
        };

        void InvalidateReview(string reason)
        {
            ticket = 0;
            review.Children.Clear();
            review.Children.Add(Card(Detail(reason)));
        }

        void ResetSelection()
        {
            chosen = -1;
            reviewButton.IsEnabled = false;
            results.Children.Clear();
            details.Children.Clear();
            activity.Children.Clear();
            details.Children.Add(Detail("Select a device in Drives to view its volumes and hardware mapping."));
            activity.Children.Add(Detail("Select a device in Drives to inspect disk-wide activity."));
            InvalidateReview("Select a drive and wait for three continuous quiet seconds, then choose Safely remove.");
        }

        string ActivityText(JsonElement report)
        {
            string Speed(string key) => report.GetProperty(key).ValueKind == JsonValueKind.Number
                ? $"{Bytes(report.GetProperty(key).GetDouble())}/s" : "—";
            return $"{report.GetProperty("phase")}  ·  Read {Speed("read")}  ·  Write {Speed("write")}";
        }

        void ShowActivity()
        {
            if (chosen < 0) return;
            var report = readings[chosen];
            reviewButton.IsEnabled = report.GetProperty("quiet").GetBoolean() && !pending;
            volumeStatus.Text = $"{ActivityText(report)}\n{report.GetProperty("guidance")}";
            if (hostIndex == 2) ShowSamples(results, report);
        }

        void SelectDevice(int index)
        {
            if (pending || index < 0 || index >= devices.Length) return;
            ResetSelection();
            chosen = index;
            var device = devices[index];
            details.Children.Clear();
            details.Children.Add(Summary(device));
            details.Children.Add(volumeStatus);
            details.Children.Add(ActionButton("View live activity", () => { GoTo(2); return Task.CompletedTask; }));
            ShowPartitions(details, device);
            activity.Children.Clear();
            activity.Children.Add(Summary(device));
            activity.Children.Add(Detail("An idle disk can still have open handles or buffered writes. Wait for Windows approval before disconnecting."));
            activity.Children.Add(results);
            ShowActivity();
        }

        void RenderDrives()
        {
            drives.Children.Clear();
            rates.Clear();
            drives.Children.Add(Detail("Boot and system disks are excluded. A drive letter alone never identifies a removable device."));
            if (devices.Length == 0)
                drives.Children.Add(Card(Detail("No external storage detected. Connect storage and refresh. Some enclosures and card readers are not supported.")));
            for (int i = 0; i < devices.Length; i++)
            {
                int index = i;
                ulong current = generation;
                var device = devices[i];
                var label = device.GetProperty("title").GetString()!;
                var button = ActionButton("Inspect", () =>
                {
                    if (!pending && current == generation) { SelectDevice(index); GoTo(1); }
                    return Task.CompletedTask;
                });
                AutomationProperties.SetName(button, $"Inspect {label}");
                var rate = Detail(ActivityText(readings[index]));
                rates.Add(rate);
                var item = new StackPanel { Spacing = 4, Children = { Summary(device), rate } };
                var row = Row(new FontIcon { Glyph = "\uEDA2", FontSize = 26 }, item, button);
                var menu = new MenuFlyout();
                void CopyItem(string title, string text)
                {
                    var entry = new MenuFlyoutItem { Text = title };
                    entry.Click += async (_, _) => await GuardAsync(() => { Copy(text); return Task.CompletedTask; });
                    menu.Items.Add(entry);
                }
                CopyItem("Copy device name", label);
                CopyItem("Copy disk interface", device.GetProperty("interface").GetString()!);
                CopyItem("Copy mount points", device.GetProperty("mounts").GetString()!);
                var remove = new MenuFlyoutItem { Text = "Review safe removal…" };
                remove.Click += async (_, _) => await GuardAsync(async () =>
                {
                    if (pending || current != generation) return;
                    SelectDevice(index);
                    await BeginReview();
                });
                if (device.GetProperty("blocked").ValueKind == JsonValueKind.Null) menu.Items.Add(remove);
                row.ContextFlyout = menu;
                drives.Children.Add(row);
            }
        }

        void Stop(string message)
        {
            timer.Stop();
            pause.Visibility = Visibility.Collapsed;
            state.Text = message;
            generation = 0;
            devices = readings = [];
            ResetSelection();
            drives.Children.Clear();
            drives.Children.Add(ActionButton("Read drives", () => Refresh(true), true));
        }

        async Task Refresh(bool inventory)
        {
            if (polling || pending) return;
            polling = true;
            if (!timer.IsRunning) state.Text = "Reading Windows disk and partition metadata…";
            try
            {
                var response = inventory ? await CallAsync(new { op = "discover" }) :
                    await CallAsync(new { op = "sample", generation });
                ulong latest = response.GetProperty("generation").GetUInt64();
                var active = response.GetProperty("ticket");
                bool changed = latest != generation;
                if (changed)
                {
                    if (chosen >= 0) Notify("Storage changed. Select the device and review its mapping again.", InfoBarSeverity.Warning);
                    ResetSelection();
                }
                if (ticket != 0 && (active.ValueKind != JsonValueKind.Number || active.GetUInt64() != ticket))
                    InvalidateReview("Activity or eligibility changed. Keep the device connected and review again.");
                generation = latest;
                var items = response.GetProperty("drives").EnumerateArray().ToArray();
                var selected = chosen >= 0 ? devices[chosen].GetRawText() : null;
                devices = items.Select(i => i.GetProperty("device")).ToArray();
                readings = items.Select(i => i.GetProperty("reading")).ToArray();
                if (inventory) nextInventory = DateTime.UtcNow.AddSeconds(6);
                if (changed || inventory) RenderDrives();
                else for (int i = 0; i < rates.Count; i++) rates[i].Text = ActivityText(readings[i]);
                if (inventory && chosen >= 0 && ticket == 0 && !hostDialog && selected != devices[chosen].GetRawText())
                {
                    var current = chosen;
                    SelectDevice(current);
                }
                ShowActivity();
                state.Text = response.GetProperty("counterError").GetString() is string error ?
                    $"Counters unavailable. Keep all drives connected. {error}" :
                    $"Monitoring local storage  ·  {DateTime.Now:T}  ·  Inventory every 6 seconds";
                pause.Visibility = Visibility.Visible;
                if (!timer.IsRunning) timer.Start();
            }
            catch
            {
                Stop("Storage unavailable. Keep the device connected. Refresh to retry.");
                throw;
            }
            finally { polling = false; }
        }

        async Task BeginReview()
        {
            if (pending || polling) { Notify("Wait for the current storage query."); return; }
            if (chosen < 0) { GoTo(0); Notify("Select a device first."); return; }
            int index = chosen;
            ulong current = generation;
            JsonElement request;
            pending = true;
            try { request = await CallAsync(new { op = "review", generation, index }); }
            finally { pending = false; }
            ticket = request.GetProperty("ticket").GetUInt64();
            ulong expected = ticket;
            review.Children.Clear();
            var device = request.GetProperty("device");
            review.Children.Add(Summary(device));
            var checklist = new StackPanel { Spacing = 8 };
            checklist.Children.Add(Heading("All volumes on this physical device will disconnect"));
            var mounts = new CheckBox { Content = "I checked every mount point on this disk." };
            var saved = new CheckBox { Content = "I finished transfers, saved my work and closed all files." };
            checklist.Children.Add(mounts);
            checklist.Children.Add(saved);
            checklist.Children.Add(Detail("Keep the device connected until Windows approves removal. A change in activity or identity cancels this review."));
            checklist.Children.Add(ActionButton("Request safe removal…", async () =>
            {
                if (mounts.IsChecked != true || saved.IsChecked != true)
                    throw new InvalidOperationException("Check the device, save your work and close open files first.");
                if (!await ConfirmAsync("Safely remove this device?",
                    $"{device.GetProperty("title")}\n{device.GetProperty("mounts")}\n\nAll partitions will disconnect. Keep the device connected until Windows approves removal.", "Confirm safe removal")) return;
                if (generation != current || chosen != index || ticket != expected || pending || polling)
                    throw new InvalidOperationException("Removal was cancelled. Review the device again.");
                pending = true;
                timer.Stop();
                try
                {
                    Notify("Rechecking device identity and activity. Keep the device connected.");
                    await Task.Delay(1000);
                    var answer = await CallAsync(new { op = "eject", generation = current, index, ticket = expected, confirmed = true });
                    if (!answer.GetProperty("approved").GetBoolean()) throw new InvalidOperationException("Approval unavailable.");
                    outcome.Text = answer.GetProperty("message").GetString() ?? "Windows approved removal.";
                    Stop("Monitoring stopped after removal. Refresh to check other drives.");
                    GoTo(0);
                    Notify(outcome.Text, InfoBarSeverity.Success);
                }
                catch
                {
                    outcome.Text = "Removal was not confirmed. Keep the device connected. Check the reason and refresh before trying again.";
                    Stop("Monitoring stopped. No automatic retry.");
                    GoTo(0);
                    throw;
                }
                finally { pending = false; }
            }));
            checklist.Children.Add(ActionButton("Cancel review", CancelReview));
            review.Children.Add(Card(checklist));
            ShowPartitions(review, device);
            GoTo(3);
        }

        async Task CancelReview()
        {
            if (pending || ticket == 0) return;
            ulong cancelled = ticket;
            InvalidateReview("Review cancelled. No removal request was sent.");
            GoTo(2);
            await CallAsync(new { op = "cancel_review", ticket = cancelled });
        }

        timer.Tick += async (_, _) =>
        {
            if (!timer.IsRunning || polling || pending || hostClosing || hostCheckingClose) return;
            bool discover = DateTime.UtcNow >= nextInventory;
            if (devices.Length > 0 || discover) await GuardAsync(() => Refresh(discover));
        };
        pause.Click += async (_, _) => await GuardAsync(async () =>
        {
            if (pending || polling) return;
            Stop("Monitoring stopped. Refresh to start a new observation.");
            await CallAsync(new { op = "cancel" });
        });
        reviewButton.Click += async (_, _) => await GuardAsync(BeginReview);
        AddAccelerator(VirtualKey.F5, VirtualKeyModifiers.None, async () => await GuardAsync(() => Refresh(true)));
        AddAccelerator(VirtualKey.E, VirtualKeyModifiers.Control, async () => await GuardAsync(BeginReview));
        AddAccelerator(VirtualKey.Escape, VirtualKeyModifiers.None, async () => await GuardAsync(CancelReview));
        Stop(state.Text);
        var inventory = new StackPanel { Spacing = 8, Children = { state, outcome, drives } };
        AddPage("Drives", "\uEDA2", Sheet(inventory), commands: new StackPanel { Orientation = Orientation.Horizontal,
            Spacing = 8, Children = { pause, ActionButton("Refresh", () => { outcome.Text = ""; return Refresh(true); }) } });
        AddPage("Volumes", "\uE7F1", Sheet(details), commands: reviewButton);
        AddPage("Activity", "\uE9D9", Sheet(activity), () => { ShowActivity(); return Task.CompletedTask; },
            ActionButton("Safely remove…", BeginReview));
        AddPage("Review", "\uE9D5", Sheet(review));
    }
}
