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

    private static TextBlock DeviceTitle(string text)
    {
        var title = Heading(text);
        title.TextWrapping = TextWrapping.Wrap;
        return title;
    }

    private static TextBlock Guidance(string text)
    {
        var note = Caption(text);
        note.TextWrapping = TextWrapping.Wrap;
        note.TextTrimming = TextTrimming.None;
        return note;
    }

    private static CheckBox Acknowledgement(string text)
    {
        var check = new CheckBox { Content = new TextBlock { Text = text, TextWrapping = TextWrapping.Wrap } };
        AutomationProperties.SetName(check, text);
        return check;
    }

    private static ProgressBar Meter(string name, double value, double total)
    {
        var bar = new ProgressBar { Value = total > 0 ? Math.Clamp(100 * value / total, 0, 100) : 0 };
        AutomationProperties.SetName(bar, name);
        return bar;
    }

    private static ScrollViewer Sheet(FrameworkElement content) =>
        new() { Content = content, Padding = new(0, 0, 10, 0) };

    private static StackPanel Summary(JsonElement device)
    {
        int partitions = device.GetProperty("partitions").GetArrayLength();
        var panel = new StackPanel { Spacing = 7 };
        panel.Children.Add(Row(new FontIcon { Glyph = "\uEDA2", FontSize = 18 },
            DeviceTitle(device.GetProperty("title").GetString()!), RustyUi.Badge(device.GetProperty("connection").ToString())));
        panel.Children.Add(RustyUi.Cells(
            (Guidance(partitions == 1 ? "1 partition" : $"{partitions:N0} partitions"), 1),
            (RustyUi.Cell(Bytes(device.GetProperty("size").GetDouble()), true), 1)));
        panel.Children.Add(Detail(device.GetProperty("mounts").GetString()!));
        if (device.GetProperty("blocked").GetString() is string reason)
            panel.Children.Add(RustyUi.Inset(Detail($"Monitor only  ·  {reason}")));
        return panel;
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
        var row = Row(new Grid(), Detail(text), copy);
        row.ColumnSpacing = 4;
        return row;
    }

    private static Grid PartitionLine(FrameworkElement volume, FrameworkElement mounts, string size, string total,
        string free, FrameworkElement used, bool header = false)
    {
        var row = RustyUi.Cells((volume, 1.8), (mounts, 2.2), (RustyUi.Cell(size, true, header), 1.25),
            (RustyUi.Cell(total, true, header), 1.25), (RustyUi.Cell(free, true, header), 1.25), (used, 1));
        row.Padding = new Thickness(6, 7, 6, 7);
        return row;
    }

    private void ShowPartitions(StackPanel panel, JsonElement device, bool mappingExpanded = false)
    {
        var partitions = device.GetProperty("partitions");
        var table = new StackPanel { Spacing = 4 };
        var header = RustyUi.Inset(PartitionLine(Caption("Volume"), Caption("Mount points"),
            "Partition size", "Capacity", "Free", RustyUi.Cell("Used", true, true), true));
        header.Padding = new Thickness(0);
        table.Children.Add(header);
        foreach (var part in partitions.EnumerateArray())
        {
            int number = part.GetProperty("number").GetInt32();
            var mounts = part.GetProperty("mounts").GetString();
            string size = Bytes(part.GetProperty("size").GetDouble());
            var volume = new StackPanel { Spacing = 3, Children = { Guidance($"Partition {number}") } };
            var paths = string.IsNullOrEmpty(mounts) ? Guidance("Not mounted") : CopyField($"partition {number} mount points", mounts);
            if (part.TryGetProperty("volume", out var fs))
            {
                double total = fs.GetProperty("total").GetDouble();
                double free = fs.GetProperty("free").GetDouble();
                double used = fs.GetProperty("used").GetDouble();
                string label = fs.GetProperty("label").GetString()!;
                volume.Children.Add(Detail($"{(label.Length == 0 ? "Unlabeled" : label)}  ·  {fs.GetProperty("format")}"));
                var usage = new StackPanel { Spacing = 5, VerticalAlignment = VerticalAlignment.Center,
                    Children = { RustyUi.Cell(total > 0 ? $"{100 * used / total:N1}%" : "—", true) } };
                if (total > 0) usage.Children.Add(Meter($"Partition {number} space used, {Bytes(used)}", used, total));
                table.Children.Add(PartitionLine(volume, paths, size, Bytes(total), Bytes(free), usage));
            }
            else
            {
                table.Children.Add(PartitionLine(volume, paths, size, "—", "—", RustyUi.Cell("—", true)));
                table.Children.Add(Guidance(part.GetProperty("problem").GetString()!));
            }
        }
        panel.Children.Add(partitions.GetArrayLength() == 0
            ? RustyUi.Empty("\uE7F1", "No partitions reported", "Check the device identity and hardware mapping before proceeding.")
            : Card(table));
        var mapping = device.GetProperty("mapping");
        var identity = new StackPanel { Spacing = 8 };
        Grid Field(string label, string value) => RustyUi.Cells((Guidance(label), 1), (CopyField(label, value), 4));
        identity.Children.Add(Field("Disk interface", device.GetProperty("interface").GetString()!));
        if (mapping.ValueKind == JsonValueKind.Object)
        {
            identity.Children.Add(Field("Disk instance", mapping.GetProperty("disk").GetString()!));
            identity.Children.Add(Field("Hardware target", mapping.GetProperty("target").GetString()!));
        }
        panel.Children.Add(new Expander
        {
            Header = "Hardware mapping", IsExpanded = mappingExpanded, HorizontalAlignment = HorizontalAlignment.Stretch,
            HorizontalContentAlignment = HorizontalAlignment.Stretch, Content = identity
        });
    }

    private static string Rate(JsonElement report, string key) => report.GetProperty(key).ValueKind == JsonValueKind.Number
        ? $"{Bytes(report.GetProperty(key).GetDouble())}/s" : "—";

    private static string QueueDepth(JsonElement report) => report.GetProperty("queue").ValueKind == JsonValueKind.Number
        ? report.GetProperty("queue").ToString() : "—";

    private static (StackPanel View, Action<JsonElement> Update) Readings(bool showGuidance)
    {
        static Grid Line(TextBlock phase, TextBlock read, TextBlock write, TextBlock queue) =>
            RustyUi.Cells((phase, 1.14), (read, 1.32), (write, 1.32), (queue, .72));
        var phase = RustyUi.Cell("");
        var read = RustyUi.Cell("", true);
        var write = RustyUi.Cell("", true);
        var queue = RustyUi.Cell("", true);
        var guidance = Detail("");
        var panel = new StackPanel { Spacing = 6, Children = {
            Line(Caption("Activity"), RustyUi.Cell("Read", true, true), RustyUi.Cell("Write", true, true), RustyUi.Cell("Queue", true, true)),
            Line(phase, read, write, queue)
        }};
        if (showGuidance) panel.Children.Add(guidance);
        void Update(JsonElement report)
        {
            phase.Text = report.GetProperty("phase").ToString();
            read.Text = Rate(report, "read");
            write.Text = Rate(report, "write");
            queue.Text = QueueDepth(report);
            if (showGuidance) guidance.Text = report.GetProperty("guidance").GetString();
        }
        return (panel, Update);
    }

    private static (StackPanel View, Action<JsonElement> Update) ActivityView(JsonElement device)
    {
        var phase = DeviceTitle("");
        var queue = RustyUi.Cell("", true);
        var guidance = Detail("");
        var status = Card(new StackPanel { Spacing = 8, Children = {
            RustyUi.Cells((phase, 1.4), (queue, 1)), guidance,
            Guidance("An idle disk can still have open handles or buffered writes. Wait for Windows approval before disconnecting.")
        }});
        var read = new DriveTrace();
        var write = new DriveTrace();
        var traces = RustyUi.Pair(read, write, 630);
        var range = Guidance("");
        var empty = RustyUi.Empty("\uE9D9", "No rate samples",
            "Read and write rates require two consecutive valid counter readings. Leave the device connected.");
        var table = new StackPanel { Spacing = 8 };
        var intervals = new Expander
        {
            Header = "Interval readings · newest first", HorizontalAlignment = HorizontalAlignment.Stretch,
            HorizontalContentAlignment = HorizontalAlignment.Stretch, Content = table
        };
        var panel = new StackPanel { Spacing = 12, Children = {
            RustyUi.Pair(Card(Summary(device)), status, 740), traces, range, empty, intervals
        }};
        var rows = new List<(TextBlock Read, ProgressBar ReadBar, TextBlock Write, ProgressBar WriteBar)>();
        double[] reads = [], writes = [];
        double peak = 0;

        void UpdateTable()
        {
            if (rows.Count > reads.Length)
            {
                table.Children.Clear();
                rows.Clear();
            }
            if (rows.Count == 0)
                table.Children.Add(RustyUi.Cells((RustyUi.Cell("Interval", true, true), .6), (RustyUi.Cell("Read", true, true), 2), (RustyUi.Cell("Write", true, true), 2)));
            for (int i = 0; i < reads.Length; i++)
            {
                if (i == rows.Count)
                {
                    var input = RustyUi.Cell("", true);
                    var output = RustyUi.Cell("", true);
                    var inputBar = Meter($"Interval {i + 1} read relative to peak", 0, 0);
                    var outputBar = Meter($"Interval {i + 1} write relative to peak", 0, 0);
                    table.Children.Add(RustyUi.Cells((RustyUi.Cell($"{i + 1}", true, true), .6),
                        (new StackPanel { Spacing = 3, Children = { input, inputBar } }, 2),
                        (new StackPanel { Spacing = 3, Children = { output, outputBar } }, 2)));
                    rows.Add((input, inputBar, output, outputBar));
                }
                int index = reads.Length - 1 - i;
                var row = rows[i];
                row.Read.Text = $"{Bytes(reads[index])}/s";
                row.Write.Text = $"{Bytes(writes[index])}/s";
                row.ReadBar.Value = peak > 0 ? 100 * reads[index] / peak : 0;
                row.WriteBar.Value = peak > 0 ? 100 * writes[index] / peak : 0;
            }
        }
        intervals.Expanding += (_, _) => UpdateTable();
        void Update(JsonElement report)
        {
            phase.Text = report.GetProperty("phase").GetString();
            queue.Text = $"Queue  {QueueDepth(report)}";
            guidance.Text = report.GetProperty("guidance").GetString();
            var history = report.GetProperty("history").EnumerateArray().ToArray();
            traces.Visibility = range.Visibility = intervals.Visibility = ShowIf(history.Length > 0);
            empty.Visibility = ShowIf(history.Length == 0);
            if (history.Length == 0) return;
            reads = history.Select(s => s.GetProperty("read").GetDouble()).ToArray();
            writes = history.Select(s => s.GetProperty("write").GetDouble()).ToArray();
            peak = Math.Max(reads.Max(), writes.Max());
            read.Update("Read", Rate(report, "read"), reads, peak);
            write.Update("Write", Rate(report, "write"), writes, peak);
            range.Text = $"{history.Length:N0} intervals across all partitions  ·  Shared peak {Bytes(peak)}/s";
            if (intervals.IsExpanded) UpdateTable();
        }
        return (panel, Update);
    }

    private void BuildPages()
    {
        var drives = new StackPanel { Spacing = 10 };
        var details = new StackPanel { Spacing = 10 };
        var activity = new StackPanel { Spacing = 10 };
        var review = new StackPanel { Spacing = 10 };
        var rates = new List<Action<JsonElement>>();
        Action<JsonElement>? updateSamples = null, updateVolume = null;
        var timer = storageTimer = DispatcherQueue.CreateTimer();
        timer.Interval = TimeSpan.FromSeconds(1);
        var state = Detail("Read local disk and volume metadata to start monitoring. User files are not scanned.");
        var outcome = Detail("");
        outcome.Visibility = Visibility.Collapsed;
        int chosen = -1;
        ulong generation = 0, ticket = 0;
        DateTime nextInventory = default;
        JsonElement[] devices = [], readings = [];
        bool polling = false, pending = false;
        var pause = new Button { Content = "Stop monitoring", Visibility = Visibility.Collapsed };
        var reviewButton = new Button { Content = "Safely remove…", IsEnabled = false };
        var activityReview = new Button { Content = "Safely remove…", IsEnabled = false };
        foreach (var button in new[] { reviewButton, activityReview })
            ToolTipService.SetToolTip(button, "Review safe removal after three quiet seconds (Ctrl+E)");
        CanClosePreviewAsync = () =>
        {
            if (pending || polling) Notify("Wait for Windows to finish the current storage query or removal request.");
            return Task.FromResult(!pending && !polling);
        };

        void InvalidateReview(string reason)
        {
            ticket = 0;
            review.Children.Clear();
            review.Children.Add(RustyUi.Empty("\uE9D5", "No active removal review", reason));
            review.Children.Add(ActionButton("View drives", () => { GoTo(0); return Task.CompletedTask; }));
        }

        void ResetSelection()
        {
            chosen = -1;
            reviewButton.IsEnabled = activityReview.IsEnabled = false;
            updateVolume = updateSamples = null;
            details.Children.Clear();
            activity.Children.Clear();
            details.Children.Add(RustyUi.Empty("\uE7F1", "Choose a physical disk",
                "Inspect a device in Drives to see its partitions, mount points and hardware mapping."));
            activity.Children.Add(RustyUi.Empty("\uE9D9", "Choose a disk to monitor",
                "Select a device in Drives to inspect read and write activity across all its partitions."));
            foreach (var panel in new[] { details, activity })
                panel.Children.Add(ActionButton("View drives", () => { GoTo(0); return Task.CompletedTask; }));
            InvalidateReview("Select a drive and wait for three continuous quiet seconds, then choose Safely remove.");
        }

        void ShowActivity()
        {
            if (chosen < 0) return;
            var report = readings[chosen];
            reviewButton.IsEnabled = activityReview.IsEnabled = report.GetProperty("quiet").GetBoolean() && !pending;
            updateVolume?.Invoke(report);
            if (hostIndex == 2) updateSamples?.Invoke(report);
        }

        void ShowVolumes(JsonElement device)
        {
            bool expanded = details.Children.OfType<Expander>().Any(panel => panel.IsExpanded);
            details.Children.Clear();
            var volume = Readings(showGuidance: true);
            updateVolume = volume.Update;
            volume.View.Children.Add(ActionButton("View live activity", () => { GoTo(2); return Task.CompletedTask; }));
            details.Children.Add(RustyUi.Pair(Card(Summary(device)), Card(volume.View), 810, .92));
            ShowPartitions(details, device, expanded);
        }

        void SelectDevice(int index)
        {
            if (pending || index < 0 || index >= devices.Length) return;
            ResetSelection();
            chosen = index;
            var device = devices[index];
            ShowVolumes(device);
            activity.Children.Clear();
            var samples = ActivityView(device);
            updateSamples = samples.Update;
            activity.Children.Add(samples.View);
            ShowActivity();
        }

        void RenderDrives()
        {
            drives.Children.Clear();
            rates.Clear();
            if (devices.Length == 0)
            {
                drives.Children.Add(RustyUi.Empty("\uEDA2", "No external storage detected",
                    "Connect a device and press F5 to refresh. Some enclosures and card readers are not supported."));
                return;
            }
            var cards = new List<FrameworkElement>();
            for (int i = 0; i < devices.Length; i++)
            {
                int index = i;
                ulong current = generation;
                var device = devices[i];
                var label = device.GetProperty("title").GetString()!;
                Task Inspect(int page)
                {
                    if (!pending && current == generation) { SelectDevice(index); GoTo(page); }
                    return Task.CompletedTask;
                }
                var button = ActionButton("Inspect volumes", () => Inspect(1), true);
                var monitor = ActionButton("Live activity", () => Inspect(2));
                AutomationProperties.SetName(button, $"Inspect {label}");
                AutomationProperties.SetName(monitor, $"Show live activity for {label}");
                var rate = Readings(showGuidance: false);
                rates.Add(rate.Update);
                rate.Update(readings[index]);
                var item = Summary(device);
                item.Children.Add(RustyUi.Inset(rate.View));
                item.Children.Add(RustyUi.Toolbar(button, monitor));
                var row = Card(item);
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
                cards.Add(row);
            }
            drives.Children.Add(RustyUi.Tiles(cards, 430, 2));
            drives.Children.Add(Guidance("Boot and system disks are excluded. A drive letter alone never identifies a removable device."));
        }

        void Stop(string message)
        {
            timer.Stop();
            pause.Visibility = Visibility.Collapsed;
            state.Text = message;
            generation = 0;
            devices = readings = [];
            rates.Clear();
            ResetSelection();
            drives.Children.Clear();
            outcome.Visibility = ShowIf(outcome.Text.Length > 0);
            drives.Children.Add(Card(Row(new FontIcon { Glyph = "\uEDA2", FontSize = 21 },
                new StackPanel { Spacing = 5, Children = {
                    DeviceTitle("Check external storage"),
                    Guidance("Inspect all volumes and watch disk activity before requesting removal. Keep the drive connected until Windows approves.")
                }}, ActionButton("Read drives", () => Refresh(true), true))));
        }

        async Task Refresh(bool inventory)
        {
            if (polling || pending) return;
            polling = true;
            if (!timer.IsRunning)
            {
                state.Text = "Reading Windows disk and partition metadata…";
                outcome.Text = "";
                outcome.Visibility = Visibility.Collapsed;
            }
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
                if (changed) RenderDrives();
                else for (int i = 0; i < rates.Count; i++) rates[i](readings[i]);
                if (inventory && chosen >= 0 && ticket == 0 && !hostDialog && selected != devices[chosen].GetRawText())
                    ShowVolumes(devices[chosen]);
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
            var checklist = new StackPanel { Spacing = 8 };
            checklist.Children.Add(DeviceTitle("All volumes on this physical device will disconnect"));
            var mounts = Acknowledgement("I checked every mount point on this disk.");
            var saved = Acknowledgement("I finished transfers, saved my work and closed all files.");
            checklist.Children.Add(mounts);
            checklist.Children.Add(saved);
            checklist.Children.Add(Detail("Keep the device connected until Windows approves removal. A change in activity or identity cancels this review."));
            var requestRemoval = ActionButton("Request safe removal…", async () =>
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
            });
            requestRemoval.IsEnabled = false;
            void CheckReadiness() => requestRemoval.IsEnabled = !pending && mounts.IsChecked == true && saved.IsChecked == true;
            mounts.Click += (_, _) => CheckReadiness();
            saved.Click += (_, _) => CheckReadiness();
            var cancel = ActionButton("Cancel review", CancelReview);
            ToolTipService.SetToolTip(cancel, "Cancel review (Esc)");
            checklist.Children.Add(RustyUi.Toolbar(requestRemoval, cancel));
            review.Children.Add(RustyUi.Pair(Card(Summary(device)), Card(checklist), 800, .82));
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
        activityReview.Click += async (_, _) => await GuardAsync(BeginReview);
        AddAccelerator(VirtualKey.F5, VirtualKeyModifiers.None, async () => await GuardAsync(() => Refresh(true)));
        AddAccelerator(VirtualKey.E, VirtualKeyModifiers.Control, async () => await GuardAsync(BeginReview));
        AddAccelerator(VirtualKey.Escape, VirtualKeyModifiers.None, async () => await GuardAsync(CancelReview));
        Stop(state.Text);
        var inventory = new StackPanel { Spacing = 8, Children = { state, outcome, drives } };
        var refresh = ActionButton("Refresh", () => Refresh(true));
        ToolTipService.SetToolTip(refresh, "Refresh drives (F5)");
        AddPage("Drives", "\uEDA2", Sheet(inventory), commands: RustyUi.Toolbar(pause, refresh));
        AddPage("Volumes", "\uE7F1", Sheet(details), commands: reviewButton);
        AddPage("Activity", "\uE9D9", Sheet(activity), () => { ShowActivity(); return Task.CompletedTask; }, activityReview);
        AddPage("Review", "\uE9D5", Sheet(review));
    }
}
