# Gameplay

> *"You're a mercenary pilot, drifting through the outer rim of civilized space. Out here, the only law is what you can enforce with your ship's cannons. The corporations pay well for rust piles and rare metals mined from the asteroid fields, but they don't tell you about the enemy patrols or the void pirates that call these deep space sectors home.*
>
> *Every mission takes you deeper into the unknown. Every asteroid you crack could be your last. But the credits are good, and in this part of the galaxy, that's all that matters. Strap in, pilot. The void awaits."*

## Missions and upgrades

Choose a ship before the first briefing. The briefing lists the objectives and shows silhouettes of enemies you may encounter. Press Space to deploy, then complete every objective to advance. Objectives include destroying ships or asteroids, surviving for a set time, and collecting scrap. Mission 5 requires defeating one Dreadnought and six enemy ships in solo play. From mission 8, two Dreadnoughts show up every three missions. Their reinforcement waves get larger in missions 11 and 14.

Missions 3, 6, 9, and every third mission after that take the campaign into [ground combat](#ground-combat) at **Rust Mine**.

After each successful mission, enter the Mercenary Market and spend scrap and rare metal on ship upgrades. **Sell scrap** converts every seven scrap into one rare metal and leaves any remainder. **Dual Cannons** adds a second shot to each volley. Alpha and Specter fire both shots forward, while Delta and Vector fire one shot forward and one backward.

Purchased ship upgrades, remaining resources, active ship shields, and ship pickup timers carry between missions during the run. At the start of each flight mission, the ship's health is restored to its current maximum. The base maximum is 150 HP.

In solo play, the first defeat offers one quick retry. Press R or select **New Run** to return to the first briefing with the same ship and difficulty. The new run starts with zero score, resources, and upgrades. Press Enter to return to the main menu after either defeat.

## Ground combat

At **Rust Mine**, leave the ship and hold a mining outpost against three waves of maintenance robots. Move with WASD or the arrow keys, aim with the mouse, and hold Space or the left mouse button to fire. Walk over [pickups](loot.md#ground-pickups) dropped by robots or supplied between waves. After the final wave, collect the gold before the timer expires.

Crates, compressors, and barriers are rearranged on each deployment. They block both pilots and robots and stop shots from either side. From the second wave, some robots flash before firing pink projectiles. Use cover to break their line of fire.

Rust Mine is part of both the solo and [LAN campaigns](local-network.md#how-a-co-op-campaign-works). After the mine, return to the market and resume ship combat in the deep-space sectors.

## Difficulty

- **Nebula (Easy)** applies a 0.8× damage multiplier and slower enemy spawns. An indicator shows where enemies will enter.
- **Supernova (Normal)** uses standard spawn intervals and damage.
- **BlackHole (Hard)** applies a 1.5× damage multiplier and faster enemy spawns.

Difficulty also changes the distribution of standard [loot drops](loot.md#drop-rates).

## Combat and scoring

- Asteroid collision damage scales with radius at 5 HP per 10 units before the difficulty multiplier. Large asteroids break into smaller fragments when shot. Large asteroids have a 10% chance of spawning as rare asteroids.
- Standard enemy bullets deal 15 base damage. The Dreadnought's cannon and ring projectiles deal 40, and its missiles deal 48. Difficulty scales the damage your ship takes.
- Player shots deal 15 base damage, or 30 with big bullets active. Weapon Tuning increases both. Player shots can intercept enemy bullets, destroying both projectiles on contact.
- Projectiles hit active shields at their outer rim. Any damage beyond the shield's remaining HP reaches the hull.
- Asteroids award 100 points each. Enemy ships and the Dreadnought award 10 points per point of maximum HP. See [Enemies](enemies.md) for individual scores. The game automatically [saves your high score](save-data.md) and shows it on the main menu.
