"""Compare complete forward/reverse speed PI pairs at fixed Id from a 12-series RTT log."""
import argparse
import re
from pathlib import Path

from analyze_id import analyze, combined


def compare(text):
    header = re.search(r'PI sweep groups=(\d+) id_ref=(-?\d+) rpm=(\d+)', text)
    count, ref, speed = map(int, header.groups())
    settings = {}
    for record in re.findall(r'leg group=(\d+) dir=(-?1) kp=(\d+) ki=(\d+)', text):
        group, direction, kp, ki = map(int, record)
        if (group, direction) in settings:
            raise ValueError('duplicate run, use one boot per log')
        settings[group, direction] = (kp, ki)
    results = analyze(text, [ref]*count)
    pairs = []
    for group, (forward, reverse) in enumerate(zip(results[::2], results[1::2])):
        gains = settings[group, 1]
        if settings[group, -1] != gains:
            raise ValueError(f'inconsistent gains for pair {group}')
        pairs.append((*gains, combined(forward, reverse), max(forward[4], reverse[4]), forward, reverse))
    return pairs


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('log', type=Path)
    pairs = compare(parser.parse_args().log.read_text())
    print('Kp Ki pooled_RMS worst_pause_ms rpm+ rpm- RMS+ RMS- pause+ pause-')
    for kp, ki, score, pause, a, b in sorted(pairs, key=lambda pair: pair[2]):
        print(kp, ki, *(f'{x:.4f}' for x in (score, pause, a[2], b[2], a[3], b[3], a[4], b[4])))
