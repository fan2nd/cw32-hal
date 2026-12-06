"""Rank ±5 rpm Id sweep points. Validate raw samples against on-board summaries."""
import argparse
import math
import re
from pathlib import Path

from analyze_closed_loop import TURN, metrics, read_laps




def analyze(text, references=None):
    if references is None:
        references = [-40*g for g in range(9)]
    expected = [(g,d,0) for g in range(len(references)) for d in (1,-1)]
    fault = re.search(r'motion timeout group=(\d+) dir=(-?1)', text)
    if fault:
        failed = (int(fault[1]), int(fault[2]), 0)
        keys = expected[:expected.index(failed)]
        end = text.rfind('leg group=', 0, fault.start())
        completed = text[:end]
        laps = read_laps(completed, set(keys), require_shutdown=False)
        pattern = (r'lap done samples=(\d+) id_ref=(-?\d+) dir=(-?1) us=(\d+) '
                   r'pause_us=(\d+) id_sum=(-?\d+) iq_sum=(-?\d+)')
        summaries = re.findall(pattern, completed)
        if len(summaries) != len(keys):
            raise ValueError('missing lap summaries before fault')
        rows = []
        for key, record in zip(keys, summaries):
            n, ref, direction, us, pause, id_sum, iq_sum = map(int,record)
            points = laps[key]
            duration, rpm, rms, quiet, h66, h264 = metrics(points, window_ticks=10)
            if (ref != references[key[0]] or direction != key[1] or n != len(points)-1
                    or points[-1][0] != us or abs(quiet-pause/1000) > 0.001):
                raise ValueError(f'inconsistent lap summary {key}')
            rows.append((ref,direction,rpm,rms,quiet,h66,h264,id_sum/n,iq_sum/n,n//10))
        print(f'Motion timeout: Id={references[failed[0]]} direction={failed[1]}. Complete laps only.')
        return rows
    records = {}
    pattern = (r'result row=(\d+) samples=(\d+) us=(\d+) travel=(-?\d+) '
               r'pause_us=(\d+) windows=(\d+) sum_q10=(-?\d+) sum_sq_q20=(\d+) '
               r'id_sum=(-?\d+) iq_sum=(-?\d+)')
    for match in re.findall(pattern, text):
        idx, *record = map(int, match)
        if idx in records and records[idx] != record:
            raise ValueError(f'conflicting summaries for row {idx}')
        records[idx] = record
    if set(records) != set(range(len(expected))):
        raise ValueError('missing summary rows')
    # The non-blocking RTT ring can wrap when the final summary follows the last
    # raw block. Complete, repeated board summaries are emitted only after MOE off.
    ends = list(re.finditer(r'lap done samples=\d+', text))
    if not ends:
        raise ValueError('no complete raw laps')
    laps = read_laps(text[:ends[-1].end()], set(expected[:len(ends)]), require_shutdown=False)
    if len(laps) != len(expected):
        print(f'Raw cross-check available for {len(laps)}/{len(expected)} laps. Using board RMS for all.')
    rows = []
    for idx, key in enumerate(expected):
        n, us, travel, pause, windows, total, squares, id_sum, iq_sum = records[idx]
        if n < 10 or windows != n//10 or us <= 0 or travel*key[1] < TURN:
            raise ValueError(f'invalid board summary {idx}')
        rpm = travel*60e6/(TURN*us)
        variance = squares/windows/1024**2 - 2*rpm*total/windows/1024 + rpm**2
        board_rms = math.sqrt(max(0, variance))
        h66 = h264 = float('nan')
        if key in laps:
            samples = laps[key]
            _, _, rms, quiet, h66, h264 = metrics(samples, window_ticks=10)
            if (n != len(samples)-1 or samples[-1][0] != us
                    or travel != samples[-1][1]-samples[0][1]
                    or abs(quiet-pause/1000) > 0.001 or abs(rms-board_rms) > 0.01):
                raise ValueError(f'raw and on-board measurements disagree for row {idx}')
        rows.append((references[key[0]], key[1], rpm, board_rms, pause/1000, h66, h264, id_sum/n, iq_sum/n, windows))
    return rows


def combined(a, b):
    return math.sqrt((a[3]**2*a[-1]+b[3]**2*b[-1])/(a[-1]+b[-1]))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('log', type=Path)
    text = parser.parse_args().log.read_text()
    header = re.search(r'learn/base/iq/id kp=(\d+) ki=(\d+) id_ref=(-?\d+) rpm=(\d+)', text)
    stages = ('learn', 'baseline', 'Iq', 'Id')
    if header:
        if not re.search(r'learn dir=-1 cumulative_q8=', text):
            raise ValueError('missing bidirectional learning result')
        rows = analyze(text, [int(header[3])] * len(stages))
    else:
        rows = analyze(text)
    print('stage' if header else 'ref', 'dir mean_rpm rms_rpm pause_ms 66_rpm 264_rpm measured_id measured_iq windows')
    for i, row in enumerate(rows):
        print(stages[i//2] if header else row[0], row[1], *(f'{x:.4f}' for x in row[2:-1]), row[-1])
    if header:
        print('stage pooled_RMS_rpm worst_pause_ms')
        for name, a, b in zip(stages[1:], rows[2::2], rows[3::2]):
            print(name, f'{combined(a,b):.4f}', max(a[4], b[4]))
        raise SystemExit
    scores = sorted((combined(a,b), a[0]) for a,b in zip(rows[::2], rows[1::2]))
    print('Id by increasing pooled RMS (rpm)')
    for score, ref in scores:
        print(ref, f'{score:.4f}')
