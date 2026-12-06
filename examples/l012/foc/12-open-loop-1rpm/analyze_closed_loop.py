"""Compare closed-loop ±1 rpm laps from defmt RTT using raw encoder displacement."""
import argparse
import math
import re
from collections import deque
from pathlib import Path

TURN = 16384
ORDERS = (66, 264)


def read_laps(text, expected=None, require_shutdown=True):
    laps = {}
    key = None
    for line in text.splitlines():
        start = re.search(r'lap group=(\d+) dir=(-?1) lap=(\d+) angle=(\d+)', line)
        if start:
            if key is not None:
                raise ValueError('missing lap end')
            group, direction, lap, angle = map(int, start.groups())
            key = group, direction, lap
            if key in laps:
                raise ValueError(f'duplicate lap {key}')
            laps[key] = [(0, angle)]
        elif 'raw=[' in line:
            if key is None:
                raise ValueError('raw samples outside lap')
            samples = laps[key]
            time, position = samples[-1]
            for word in map(int, re.search(r'raw=\[([0-9, ]+)\]', line)[1].split(',')):
                dt, angle = divmod(word, 65536)
                if not 500 <= dt <= 1500 or angle >= TURN:
                    raise ValueError('invalid encoder sample or interval')
                time += dt
                position += (angle-position+TURN//2) % TURN - TURN//2
                samples.append((time, position))
        elif 'lap done' in line:
            if key is None:
                raise ValueError('unexpected lap end')
            points = laps[key]
            count = re.search(r'lap done samples=(\d+)', line)
            if count is None or len(points)-1 != int(count[1]):
                raise ValueError(f'missing raw samples {key}')
            if (points[-1][1]-points[0][1])*key[1] < TURN:
                raise ValueError(f'incomplete angular coverage {key}')
            key = None
    if expected is None:
        expected = {(g,d,i) for g in range(3) for d in (1,-1) for i in range(2 if g==0 else 1)}
    if key is not None or laps.keys() != expected or (require_shutdown and 'test complete: bridge off' not in text):
        raise ValueError(f'incomplete test, observed laps {list(laps)}')
    return laps


def longest_pause(samples):
    # Longest contiguous interval whose raw angle spans at most two encoder counts.
    minima, maxima = deque(), deque()
    left = longest = 0
    for i, (time, pos) in enumerate(samples):
        while minima and samples[minima[-1]][1] >= pos:
            minima.pop()
        while maxima and samples[maxima[-1]][1] <= pos:
            maxima.pop()
        minima.append(i)
        maxima.append(i)
        while samples[maxima[0]][1] - samples[minima[0]][1] > 2:
            left = min(maxima[0], minima[0]) + 1
            if maxima[0] < left:
                maxima.popleft()
            if minima[0] < left:
                minima.popleft()
        longest = max(longest, time - samples[left][0])
    return longest / 1000


def metrics(samples, window_ticks=None):
    duration, end = samples[-1]
    mean = (end - samples[0][1]) * 60e6 / (TURN * duration)
    rows = []
    t0,p0 = samples[0]
    for i,(t,p) in enumerate(samples[1:],1):
        if (i % window_ticks if window_ticks else t-t0 < 50_000):
            continue
        speed = (p-p0)*60e6 / (TURN*(t-t0))
        phase = math.tau*(p+p0)/(2*TURN)
        basis = [1, *(v for n in ORDERS for v in (math.cos(n*phase),math.sin(n*phase)))]
        rows.append((speed,basis,t-t0))
        t0,p0 = t,p
    rms = math.sqrt(sum(w*(v-mean)**2 for v,_,w in rows)/sum(w for _,_,w in rows))
    a = [[sum(w*b[i]*(b+[v])[j] for v,b,w in rows) for j in range(6)] for i in range(5)]
    for i in range(5):
        pivot = max(range(i,5), key=lambda j: abs(a[j][i]))
        a[i],a[pivot] = a[pivot],a[i]
        scale = a[i][i]
        a[i] = [v/scale for v in a[i]]
        for j in range(5):
            if j != i:
                scale = a[j][i]
                a[j] = [v-scale*u for v,u in zip(a[j],a[i])]
    return duration/1e6,mean,rms,longest_pause(samples),*(math.hypot(a[i][-1],a[i+1][-1]) for i in (1,3))


LAPS = [(g,d,i) for g in range(3) for d in (1,-1) for i in range(2 if g==0 else 1)]


def board_results(text):
    pattern = (r'result row=(\d+) samples=(\d+) us=(\d+) travel=(-?\d+) '
               r'pause_us=(\d+) windows=(\d+) sum_q10=(-?\d+) sum_sq_q20=(\d+) '
               r'harmonic_ticks=(\d+) peak_counts=(\d+)')
    records = {}
    for record in re.findall(pattern,text):
        idx,n,ticks,travel,pause,windows,total,squares,active,peak = map(int,record)
        if idx >= len(LAPS) or travel*LAPS[idx][1] < TURN or not n or not windows:
            raise ValueError(f'invalid board summary {idx}')
        mean = travel*60e6/(TURN*ticks)
        variance = squares/windows/(1024**2) - 2*mean*total/windows/1024 + mean**2
        row = (n,ticks/1e6,mean,math.sqrt(max(0,variance)),pause/1000,active/n,peak)
        if idx in records and records[idx] != row:
            raise ValueError(f'conflicting board summaries {idx}')
        records[idx] = row
    if len(records)!=len(LAPS):
        raise ValueError(f'incomplete board summaries {sorted(records)}')
    return {key:records[i] for i,key in enumerate(LAPS)}


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('log',type=Path)
    args = parser.parse_args()
    text = args.log.read_text()
    board = board_results(text)
    try:
        samples = read_laps(text)
    except ValueError as error:
        print(f'Raw RTT incomplete ({error}); reporting complete on-board summaries.')
        samples = {}
    print('group dir lap samples  sec  mean_rpm  rms_rpm  pause_ms  harmonic_fraction  peak_counts  66_rpm  264_rpm')
    for key,(count,*row) in board.items():
        orders = []
        if key in samples:
            points = samples[key]
            duration,mean,rms,pause,*orders = metrics(points)
            if (len(points)-1 != count or abs(row[0]-duration)>1e-5
                    or abs(row[1]-mean)>1e-5 or abs(row[3]-pause)>0.001):
                raise ValueError(f'raw encoder and board summary disagree for {key}')
        print(*key,count,*(f'{x:.4f}' for x in [*row,*orders]))
