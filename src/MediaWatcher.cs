using System;
using System.IO;
using System.Threading.Tasks;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using Windows.Media.Control;

namespace BarDock;

/// <summary>
/// What is playing right now, from the same Windows media controls the volume flyout uses
/// (Spotify, browsers, the Media Player app…), plus play/pause/next/previous.
/// </summary>
internal sealed class MediaWatcher
{
    private readonly Dispatcher _ui;
    private GlobalSystemMediaTransportControlsSessionManager? _mgr;
    private GlobalSystemMediaTransportControlsSession? _session;

    public bool HasMedia { get; private set; }
    public bool IsPlaying { get; private set; }
    public string Title { get; private set; } = "";
    public string Artist { get; private set; } = "";
    public string Source { get; private set; } = "";
    public ImageSource? Cover { get; private set; }
    public TimeSpan Position { get; private set; }
    public TimeSpan Duration { get; private set; }
    /// <summary>The playing app lets others move its position (most players and browsers do).</summary>
    public bool CanSeek { get; private set; }
    private TimeSpan _start;
    private DateTimeOffset _positionAt;
    private int _coverGen;

    public event Action? Changed;

    public MediaWatcher(Dispatcher ui) { _ui = ui; }

    public async Task StartAsync()
    {
        try
        {
            _mgr = await GlobalSystemMediaTransportControlsSessionManager.RequestAsync();
            _mgr.CurrentSessionChanged += (_, _) => _ui.BeginInvoke(new Action(Attach));
            _ = _ui.BeginInvoke(new Action(Attach));
        }
        catch (Exception ex) { Log.Write("media: " + ex.Message); }
    }

    /// <summary>The playback position now, moving on smoothly between updates from the app.</summary>
    public TimeSpan LivePosition
    {
        get
        {
            if (!IsPlaying || _positionAt == default) return Position;
            var p = Position + (DateTimeOffset.Now - _positionAt);
            return Duration > TimeSpan.Zero && p > Duration ? Duration : p;
        }
    }

    private void Attach()
    {
        if (_session != null)
        {
            _session.MediaPropertiesChanged -= OnProps;
            _session.PlaybackInfoChanged -= OnPlayback;
            _session.TimelinePropertiesChanged -= OnTimeline;
        }
        _session = _mgr?.GetCurrentSession();
        if (_session == null)
        {
            HasMedia = false; IsPlaying = false; Title = Artist = ""; Cover = null;
            Changed?.Invoke();
            return;
        }
        _session.MediaPropertiesChanged += OnProps;
        _session.PlaybackInfoChanged += OnPlayback;
        _session.TimelinePropertiesChanged += OnTimeline;
        Source = _session.SourceAppUserModelId ?? "";
        ReadPlayback();
        ReadTimeline();
        _ = ReadPropsAsync();
    }

    private void OnProps(GlobalSystemMediaTransportControlsSession s, MediaPropertiesChangedEventArgs e) =>
        _ui.BeginInvoke(new Action(() => _ = ReadPropsAsync()));

    private void OnPlayback(GlobalSystemMediaTransportControlsSession s, PlaybackInfoChangedEventArgs e) =>
        _ui.BeginInvoke(new Action(() => { ReadPlayback(); Changed?.Invoke(); }));

    private void OnTimeline(GlobalSystemMediaTransportControlsSession s, TimelinePropertiesChangedEventArgs e) =>
        _ui.BeginInvoke(new Action(() => { ReadTimeline(); Changed?.Invoke(); }));

    private void ReadPlayback()
    {
        try
        {
            var info = _session?.GetPlaybackInfo();
            IsPlaying = info?.PlaybackStatus == GlobalSystemMediaTransportControlsSessionPlaybackStatus.Playing;
            CanSeek = info?.Controls?.IsPlaybackPositionEnabled == true;
        }
        catch { IsPlaying = false; CanSeek = false; }
    }

    private void ReadTimeline()
    {
        try
        {
            var t = _session?.GetTimelineProperties();
            if (t == null) return;
            Position = t.Position - t.StartTime;
            Duration = t.EndTime - t.StartTime;
            _start = t.StartTime;
            _positionAt = t.LastUpdatedTime;
        }
        catch { }
    }

    private async Task ReadPropsAsync()
    {
        var session = _session;
        if (session == null) return;
        string step = "properties";
        try
        {
            var p = await session.TryGetMediaPropertiesAsync();
            if (session != _session) return;
            string oldTitle = Title;
            Title = p?.Title ?? "";
            Artist = p?.Artist ?? "";
            if (string.IsNullOrEmpty(Artist)) Artist = p?.AlbumTitle ?? "";
            HasMedia = Title.Length > 0;
            // Players often send a new song's name first and its artwork a moment later. Keep the old cover
            // until then rather than flashing the placeholder; drop it if no artwork follows.
            if (p?.Thumbnail == null && Title != oldTitle && Cover != null)
            {
                int gen = ++_coverGen;
                _ = _ui.BeginInvoke(new Action(async () =>
                {
                    await Task.Delay(1500);
                    if (gen == _coverGen && _session == session) { Cover = null; Changed?.Invoke(); }
                }));
            }
            else if (p?.Thumbnail == null && Title != oldTitle) Cover = null;
            if (p?.Thumbnail != null)
            {
                step = "cover";
                using var ras = await p.Thumbnail.OpenReadAsync();
                using var stream = ras.AsStreamForRead();
                var ms = new MemoryStream();
                await stream.CopyToAsync(ms);
                ms.Position = 0;
                var bmp = new BitmapImage();
                bmp.BeginInit();
                bmp.CacheOption = BitmapCacheOption.OnLoad;
                bmp.DecodePixelWidth = 160;
                bmp.StreamSource = ms;
                bmp.EndInit();
                bmp.Freeze();
                if (session != _session) return;
                _coverGen++;
                Cover = bmp;
            }
        }
        catch (Exception ex)
        {
            // The player closed or moved on to another session while we were reading it: nothing to report.
            // Its COM object then answers "disconnected" or "server unavailable".
            bool gone = session != _session || ex.HResult is unchecked((int)0x80010108) or unchecked((int)0x800706BA) or unchecked((int)0x80010012);
            if (!gone) Log.Write($"media {step}: {ex.GetType().Name} 0x{ex.HResult:X8} {ex.Message}".TrimEnd());
        }
        Changed?.Invoke();
    }

    /// <summary>Jump to a point in the song. Shown straight away; the app confirms with a timeline update.</summary>
    public async void Seek(TimeSpan to)
    {
        var session = _session;
        if (session == null || !CanSeek) return;
        if (Duration > TimeSpan.Zero) to = TimeSpan.FromTicks(Math.Clamp(to.Ticks, 0, Duration.Ticks));
        Position = to;
        _positionAt = DateTimeOffset.Now;
        Changed?.Invoke();
        try { await session.TryChangePlaybackPositionAsync((_start + to).Ticks); }
        catch (Exception ex) { Log.Write("media seek: " + ex.Message); }
    }

    public async void PlayPause() { try { if (_session != null) await _session.TryTogglePlayPauseAsync(); } catch { } }
    public async void Next() { try { if (_session != null) await _session.TrySkipNextAsync(); } catch { } }
    public async void Previous() { try { if (_session != null) await _session.TrySkipPreviousAsync(); } catch { } }
}
