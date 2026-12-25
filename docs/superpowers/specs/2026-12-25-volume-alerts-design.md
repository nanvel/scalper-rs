# Volume alerts

## Intent

Alert when the current candle's volume reaches a level set on the volume pane, similar to price alerts. The trader is
watching the chart and acts on it when the alert fires.

## Goals

Decided with the user:

- Only the current (last) candle can trigger an alert; past candles never do.
- One level per interval. Only the interval on screen is checked; hidden intervals are not tracked.
- An alert fires once and is then removed.
- `C` clears the volume alerts of all intervals, along with price alerts and orders.

Proposed in the conversation:

- `Shift + click` in the volume pane sets the level of the interval on screen. A new click replaces it.
- If the current candle is already at or above the level when it is set, the alert waits for a later candle.
- Levels survive interval changes. If the current candle reached the level while another interval was on screen, the
  alert fires on return.
- Firing plays the price alert sound and logs `Volume alert triggered at <volume> (<interval>)`.

## Non-goals

- Tracking volume for intervals that are not on screen.
- Repeating alerts, several levels per interval, or keeping alerts between sessions.
- Changing `Ctrl + click`, which still sends an order at the price under the cursor, in the volume pane too.

## What the user sees

- **Level:** a line across the volume pane in the alert color, labelled with the volume.
- **Cursor:** in the volume pane, holding Shift shows a line and `VOL ALERT <volume>`. Without Shift there is no cursor
  line there, as today.
- **After firing:** the line becomes a thicker "last triggered" marker for that interval, like the price one. It goes
  away on `C` or when a new level is set. It is not drawn when it is above the pane's scale.
- **Scale:** the tallest visible volume bar or the level, whichever is higher, sits at 80% of the pane. There is always
  room to click above the level, so repeated clicks can raise it far past recent volume. Open interest bars keep their
  own scale.

## Behaviour details

- The volume pane is the candles area's bottom `volume_height` pixels. `Shift + click` anywhere else still sets a price
  alert. Clicks in the pane no longer create a hidden price alert.
- A click before candles have loaded, or one that maps to zero volume, does nothing.
- The check is skipped while the loaded candles belong to a different interval than the one on screen.
- The check also waits for the stream to update the candle: reloaded history can briefly end on a past one.
- Bars, level line, cursor label and click all use one volume scale, so the level set is the level previewed.
- Help overlay and README: `Shift + click` in the volume pane is listed as `volume alert for the current interval`.
  The changelog gets an entry too.

## Approaches

1. **Fire once, then remove (picked).** Works like price alerts and cannot nag, but must be set again after each spike.
2. **Keep the level and fire at most once per candle.** Never needs resetting, but can sound every minute on 1M.

The user picked 1.

## Testing

- Alert model: fires at the level, fires once, is separate per interval, waits for a later candle when already
  exceeded, is replaced by a new level, and is cleared for all intervals.
- App: the command sets the level for the interval on screen, firing logs with the alert sound, `C` clears, and candles
  of another interval are ignored.
- Click routing: the volume pane gives a volume alert, elsewhere a price alert.
- Scale: pixel and volume conversions agree, and the scale stretches for a high level.

## Left to the builder

Type names, where the scale lives, and how clicks carry their target.
