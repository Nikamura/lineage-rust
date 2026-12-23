#!/usr/bin/env python3
"""Expected particle states for `twenty_synthetic_cases_against_python` in crates/killer-render/tests/particles.rs.

A second, separate implementation of the few emitter rules that the test's fixture uses: a steady birth rate, straight
flight under an acceleration, respawning at the end of a life, the size and colour curves, fading and opacity. Nothing in
the fixture is random. Every number is rounded to 32 bits after each step, as in the client, because births and deaths fall
exactly on a frame.

Prints one line per living particle: case, tick, slot, position (3), size (3), colour (4). Keep `fixture` in the test and the
constants below the same.
"""
from struct import pack, unpack

TICKS = (15, 60, 300)
MAX_PARTICLES, LIFETIME = 12, 4.0
START, VELOCITY, ACCELERATION, SIZE = (5.0, 2.0, 1.0), (10.0, 4.0, 3.0), (0.0, 0.0, 2.0), (5.0, 7.0, 9.0)
ACTOR = (100.0, 200.0, 300.0)
FADE_IN_END, FADE_OUT_START, OPACITY = 0.5, 2.0, 0.5
FIRST_COLOR, LAST_COLOR = (255, 255, 255, 255), (64, 128, 255, 128)
STYLES = ("regular", "alpha blend", "modulated", "translucent", "alpha modulate", "darken", "brighten")
INDEPENDENT, RELATIVE, ROTATED = 0, 1, 4


def f32(value):
    return unpack("f", pack("f", value))[0]


def add(a, b, scale=1.0):
    return tuple(f32(x + f32(y * scale)) for x, y in zip(a, b))


DT = f32(1.0 / 30.0)


class Particle:
    def __init__(self, coordinates, age):
        self.acceleration = ACCELERATION
        self.position = START
        self.velocity = add(VELOCITY, ACCELERATION, age)
        if coordinates == ROTATED:  # the actor faces a quarter turn to the left
            self.position, self.velocity, self.acceleration = (
                (-y, x, z) for x, y, z in (self.position, self.velocity, self.acceleration))
        if coordinates != RELATIVE:
            self.position = add(self.position, ACTOR)
        self.position = add(self.position, self.velocity, age)
        self.time = age

    def move(self):
        self.velocity = add(self.velocity, self.acceleration, DT)
        self.position = add(self.position, self.velocity, DT)


def size(case, time):
    start = (SIZE[0],) * 3 if case % 8 == 0 else SIZE  # a sprite that faces the camera is square
    if case % 2 == 0:
        scale = 1.0 / (time + 1.0)
    else:  # from 1 to 2, twice in a life
        scale = 1.0 + 2.0 * time / LIFETIME % 1.0
    return tuple(value * scale for value in start)


def color(case, time):
    style = STYLES[case % 7]
    life = time / LIFETIME
    rgba = [int(a + life * (b - a)) for a, b in zip(FIRST_COLOR, LAST_COLOR)]
    if style != "alpha blend":
        rgba[3] = 255
    gone = 0.0
    if time > FADE_OUT_START:
        gone = (time - FADE_OUT_START) / (LIFETIME - FADE_OUT_START)
    elif time < FADE_IN_END:
        gone = (FADE_IN_END - time) / FADE_IN_END
    if gone:
        if style == "modulated":  # grey changes nothing under it
            rgba = [127, 127, 127, 255 - int(255 * gone)]
        elif style == "alpha blend":
            rgba[3] = int(max(rgba[3] - 255 * gone, 0))
        else:
            rgba = [int(channel * (1 - gone)) for channel in rgba]
    if style in ("alpha blend", "modulated", "alpha modulate"):
        rgba[3] = int(rgba[3] * OPACITY)
    elif style != "regular":
        rgba[:3] = [int(channel * OPACITY) for channel in rgba[:3]]
    return rgba


def simulate(case):
    coordinates = (INDEPENDENT, RELATIVE, ROTATED)[case % 3]
    rate = MAX_PARTICLES / LIFETIME
    particles, waiting = [], 0.0
    for tick in range(1, max(TICKS) + 1):
        newborn = None
        if len(particles) < MAX_PARTICLES:
            due = f32(waiting + f32(rate * DT))
            if due >= 1.0:
                newborn = Particle(coordinates, f32(f32(DT + f32(waiting / rate)) - f32(1.0 / rate)))
                particles.append(newborn)
            waiting = f32(due % 1.0)
        for slot, particle in enumerate(particles):
            if particle is newborn:
                continue  # its age already covers this frame
            particle.time = f32(particle.time + DT)
            if particle.time > LIFETIME:
                particles[slot] = Particle(coordinates, f32(particle.time - LIFETIME))
            else:
                particle.move()
        if tick in TICKS:
            for slot, particle in enumerate(particles):
                yield tick, slot, *particle.position, *size(case, particle.time), *color(case, particle.time)


if __name__ == "__main__":
    for case in range(20):
        for row in simulate(case):
            print(case, *row)
