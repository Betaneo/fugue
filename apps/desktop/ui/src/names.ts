const COMPOSERS = [
  "Bach",
  "Handel",
  "Vivaldi",
  "Haydn",
  "Mozart",
  "Beethoven",
  "Schubert",
  "Chopin",
  "Liszt",
  "Brahms",
  "Ravel",
  "Satie",
  "Debussy",
  "Fauré",
  "Clara",
  "Fanny",
  "Hildegard",
  "Purcell",
  "Scarlatti",
  "Telemann",
  "Bartók",
  "Villa-Lobos",
  "Chiquinha",
  "Nazareth",
];

export function pickName(taken: Iterable<string>): string {
  const used = new Set(taken);
  return COMPOSERS.find((name) => !used.has(name)) ?? `Voice ${used.size + 1}`;
}
