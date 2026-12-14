#include <inttypes.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "biomenoise.h"
#include "biomes.h"
#include "generator.h"
#include "noise.h"
#include "rng.h"
#include "util.h"

#define MAX_LIST 65536

#ifndef CUBIOMES_COMMIT
#define CUBIOMES_COMMIT "unknown"
#endif

static const char *arg_value(int argc, char **argv, const char *name, const char *fallback)
{
    for (int i = 2; i + 1 < argc; i++)
        if (strcmp(argv[i], name) == 0)
            return argv[i + 1];
    return fallback;
}

static int arg_flag(int argc, char **argv, const char *name)
{
    for (int i = 2; i < argc; i++)
        if (strcmp(argv[i], name) == 0)
            return 1;
    return 0;
}

static int parse_doubles(const char *text, double *out, int max)
{
    int n = 0;
    char *copy = strdup(text);
    char *save = NULL;
    for (char *tok = strtok_r(copy, ",:", &save); tok && n < max; tok = strtok_r(NULL, ",:", &save))
        out[n++] = strtod(tok, NULL);
    free(copy);
    return n;
}

static int parse_ints(const char *text, int *out, int max)
{
    int n = 0;
    char *copy = strdup(text);
    char *save = NULL;
    for (char *tok = strtok_r(copy, ",:", &save); tok && n < max; tok = strtok_r(NULL, ",:", &save))
        out[n++] = (int)strtol(tok, NULL, 10);
    free(copy);
    return n;
}

static void print_meta(const char *mode, const char *mc_text, int mc, uint64_t seed, int dim)
{
    printf("\"meta\":{\"tool\":\"tools/oracles/cubiomes/dump.c\",\"oracle\":\"cubiomes\","
           "\"oracle_commit\":\"%s\",\"oracle_licence\":\"MIT\","
           "\"oracle_source\":\"github.com/Cubitect/cubiomes\",\"mode\":\"%s\",\"mc\":\"%s\","
           "\"mc_name\":\"%s\",\"seed\":\"%" PRId64 "\",\"dim\":%d}",
           CUBIOMES_COMMIT, mode, mc_text, mc > 0 ? mc2str(mc) : "n/a", (int64_t)seed, dim);
}

static int seen_ids[512];
static int seen_count;

static void note_id(int id)
{
    for (int i = 0; i < seen_count; i++)
        if (seen_ids[i] == id)
            return;
    if (seen_count < 512)
        seen_ids[seen_count++] = id;
}

static void print_names(int mc)
{
    printf("\"biome_names\":{");
    for (int i = 0; i < seen_count; i++)
    {
        const char *name = biome2str(mc, seen_ids[i]);
        printf("%s\"%d\":\"%s\"", i ? "," : "", seen_ids[i], name ? name : "none");
    }
    printf("}");
}

static int mode_biomes(int argc, char **argv)
{
    const char *mc_text = arg_value(argc, argv, "--mc", "1.21 WD");
    int mc = str2mc(mc_text);
    if (mc < 0)
    {
        fprintf(stderr, "unknown --mc %s\n", mc_text);
        return 2;
    }
    uint64_t seed = (uint64_t)strtoll(arg_value(argc, argv, "--seed", "0"), NULL, 10);
    int dim = atoi(arg_value(argc, argv, "--dim", "0"));
    int surface = arg_flag(argc, argv, "--surface");
    static int levels[256];
    int level_count = parse_ints(arg_value(argc, argv, "--qy", "15"), levels, 256);
    static int chunks[2 * MAX_LIST];
    int chunk_count;
    int grid = atoi(arg_value(argc, argv, "--grid", "0"));
    if (grid > 0)
    {
        int step = atoi(arg_value(argc, argv, "--step", "16"));
        if (grid * grid > MAX_LIST)
        {
            fprintf(stderr, "grid too large\n");
            return 2;
        }
        chunk_count = 0;
        for (int j = 0; j < grid; j++)
            for (int i = 0; i < grid; i++)
            {
                chunks[2 * chunk_count] = (i - grid / 2) * step;
                chunks[2 * chunk_count + 1] = (j - grid / 2) * step;
                chunk_count++;
            }
    }
    else
    {
        chunk_count = parse_ints(arg_value(argc, argv, "--chunks", "0:0"), chunks, 2 * MAX_LIST) / 2;
    }

    Generator g;
    setupGenerator(&g, mc, 0);
    applySeed(&g, dim, seed);

    printf("{");
    print_meta("biomes", mc_text, mc, seed, dim);
    printf(",\"layout\":\"index = qz * 4 + qx within the chunk, quart coordinates qx = cx * 4 + i\",\"chunks\":[");
    for (int c = 0; c < chunk_count; c++)
    {
        int cx = chunks[2 * c], cz = chunks[2 * c + 1];
        printf("%s{\"cx\":%d,\"cz\":%d,\"levels\":{", c ? "," : "", cx, cz);
        for (int l = 0; l < level_count; l++)
        {
            Range r = {4, cx * 4, cz * 4, 4, 4, levels[l], 1};
            int ids[16];
            if (genBiomes(&g, ids, r) != 0)
            {
                fprintf(stderr, "genBiomes failed\n");
                return 1;
            }
            printf("%s\"%d\":[", l ? "," : "", levels[l]);
            for (int i = 0; i < 16; i++)
            {
                note_id(ids[i]);
                printf("%s%d", i ? "," : "", ids[i]);
            }
            printf("]");
        }
        printf("}");
        if (surface && mc >= MC_1_18 && dim == 0)
        {
            int ids[16];
            double heights[16];
            for (int i = 0; i < 16; i++)
            {
                int qx = cx * 4 + (i & 3), qz = cz * 4 + (i >> 2);
                int64_t np[6];
                sampleBiomeNoise(&g.bn, np, qx, 0, qz, NULL, SAMPLE_NO_BIOME);
                heights[i] = np[NP_DEPTH] / 76.0;
                int qy = (int)floor(heights[i] / 4.0);
                ids[i] = getBiomeAt(&g, 4, qx, qy, qz);
                note_id(ids[i]);
            }
            printf(",\"surface\":{\"approx_height\":[");
            for (int i = 0; i < 16; i++)
                printf("%s%.9g", i ? "," : "", heights[i]);
            printf("],\"biomes\":[");
            for (int i = 0; i < 16; i++)
                printf("%s%d", i ? "," : "", ids[i]);
            printf("]}");
        }
        printf("}");
    }
    printf("],");
    print_names(mc);
    printf("}\n");
    return 0;
}

static int mode_points(int argc, char **argv)
{
    const char *mc_text = arg_value(argc, argv, "--mc", "1.21 WD");
    int mc = str2mc(mc_text);
    if (mc < 0)
    {
        fprintf(stderr, "unknown --mc %s\n", mc_text);
        return 2;
    }
    uint64_t seed = (uint64_t)strtoll(arg_value(argc, argv, "--seed", "0"), NULL, 10);
    int dim = atoi(arg_value(argc, argv, "--dim", "0"));
    static int points[3 * MAX_LIST];
    int count = parse_ints(arg_value(argc, argv, "--qpoints", "0:0:0"), points, 3 * MAX_LIST) / 3;
    int scale = atoi(arg_value(argc, argv, "--scale", "4"));
    if (scale != 1 && scale != 4)
    {
        fprintf(stderr, "--scale must be 1 or 4\n");
        return 2;
    }

    Generator g;
    setupGenerator(&g, mc, 0);
    applySeed(&g, dim, seed);

    printf("{");
    print_meta("points", mc_text, mc, seed, dim);
    printf(",\"scale\":%d,\"layout\":\"one id per point x:y:z at the given scale (4: quarts, 1: blocks through cubiomes' voronoi zoom)\",\"ids\":[", scale);
    for (int p = 0; p < count; p++)
    {
        int id = getBiomeAt(&g, scale, points[3 * p], points[3 * p + 1], points[3 * p + 2]);
        note_id(id);
        printf("%s%d", p ? "," : "", id);
    }
    printf("],");
    print_names(mc);
    printf("}\n");
    return 0;
}

static int mode_climate(int argc, char **argv)
{
    const char *mc_text = arg_value(argc, argv, "--mc", "1.21 WD");
    int mc = str2mc(mc_text);
    if (mc < MC_1_18)
    {
        fprintf(stderr, "climate needs --mc 1.18 or later\n");
        return 2;
    }
    uint64_t seed = (uint64_t)strtoll(arg_value(argc, argv, "--seed", "0"), NULL, 10);
    static double points[3 * MAX_LIST];
    int count = parse_doubles(arg_value(argc, argv, "--points", "0:0:0"), points, 3 * MAX_LIST) / 3;

    Generator g;
    setupGenerator(&g, mc, 0);
    applySeed(&g, DIM_OVERWORLD, seed);

    static const char *names[] = {"temperature", "humidity", "continentalness", "erosion", "shift", "weirdness"};
    printf("{");
    print_meta("climate", mc_text, mc, seed, 0);
    printf(",\"points\":[");
    for (int p = 0; p < count; p++)
    {
        double x = points[3 * p], y = points[3 * p + 1], z = points[3 * p + 2];
        printf("%s{\"x\":%.17g,\"y\":%.17g,\"z\":%.17g,\"raw\":{", p ? "," : "", x, y, z);
        for (int i = 0; i < NP_MAX; i++)
            printf("%s\"%s\":%.17g", i ? "," : "", names[i], sampleDoublePerlin(&g.bn.climate[i], x, y, z));
        printf("}");
        int64_t np[6];
        sampleBiomeNoise(&g.bn, np, (int)floor(x), (int)floor(y), (int)floor(z), NULL, SAMPLE_NO_BIOME);
        printf(",\"quantized_at_quart\":[%" PRId64 ",%" PRId64 ",%" PRId64 ",%" PRId64 ",%" PRId64 ",%" PRId64 "]}",
               np[0], np[1], np[2], np[3], np[4], np[5]);
    }
    printf("]}\n");
    return 0;
}

static int mode_rng(int argc, char **argv)
{
    uint64_t seed = (uint64_t)strtoll(arg_value(argc, argv, "--seed", "0"), NULL, 10);
    int count = atoi(arg_value(argc, argv, "--count", "8"));

    printf("{");
    print_meta("rng", "n/a", 0, seed, 0);
    Xoroshiro xr;
    xSetSeed(&xr, seed);
    printf(",\"xoroshiro\":{\"lo\":\"%" PRIu64 "\",\"hi\":\"%" PRIu64 "\",\"next_long\":[", xr.lo, xr.hi);
    for (int i = 0; i < count; i++)
        printf("%s\"%" PRId64 "\"", i ? "," : "", (int64_t)xNextLong(&xr));
    xSetSeed(&xr, seed);
    printf("],\"next_int_100\":[");
    for (int i = 0; i < count; i++)
        printf("%s%d", i ? "," : "", xNextInt(&xr, 100));
    xSetSeed(&xr, seed);
    printf("],\"next_int_1000003\":[");
    for (int i = 0; i < count; i++)
        printf("%s%d", i ? "," : "", xNextInt(&xr, 1000003));
    xSetSeed(&xr, seed);
    printf("],\"next_double\":[");
    for (int i = 0; i < count; i++)
        printf("%s%.17g", i ? "," : "", xNextDouble(&xr));
    xSetSeed(&xr, seed);
    printf("],\"next_float\":[");
    for (int i = 0; i < count; i++)
        printf("%s%.9g", i ? "," : "", (double)xNextFloat(&xr));
    printf("]},\"java\":{\"next_int_100\":[");
    uint64_t s;
    setSeed(&s, seed);
    for (int i = 0; i < count; i++)
        printf("%s%d", i ? "," : "", nextInt(&s, 100));
    setSeed(&s, seed);
    printf("],\"next_int_64\":[");
    for (int i = 0; i < count; i++)
        printf("%s%d", i ? "," : "", nextInt(&s, 64));
    setSeed(&s, seed);
    printf("],\"next_int_1000003\":[");
    for (int i = 0; i < count; i++)
        printf("%s%d", i ? "," : "", nextInt(&s, 1000003));
    setSeed(&s, seed);
    printf("],\"next_long\":[");
    for (int i = 0; i < count; i++)
        printf("%s\"%" PRId64 "\"", i ? "," : "", (int64_t)nextLong(&s));
    setSeed(&s, seed);
    printf("],\"next_float\":[");
    for (int i = 0; i < count; i++)
        printf("%s%.9g", i ? "," : "", (double)nextFloat(&s));
    setSeed(&s, seed);
    printf("],\"next_double\":[");
    for (int i = 0; i < count; i++)
        printf("%s%.17g", i ? "," : "", nextDouble(&s));
    printf("]}}\n");
    return 0;
}

static int mode_noise(int argc, char **argv)
{
    uint64_t lo = strtoull(arg_value(argc, argv, "--lo", "0"), NULL, 10);
    uint64_t hi = strtoull(arg_value(argc, argv, "--hi", "0"), NULL, 10);
    int first_octave = atoi(arg_value(argc, argv, "--first-octave", "-7"));
    double amps[32];
    int amp_count = parse_doubles(arg_value(argc, argv, "--amps", "1,1"), amps, 32);
    static double points[3 * MAX_LIST];
    int count = parse_doubles(arg_value(argc, argv, "--points", "0:0:0"), points, 3 * MAX_LIST) / 3;

    if (first_octave < -12 || first_octave > 0 || amp_count < 2 || first_octave + amp_count > 1)
    {
        fprintf(stderr, "octave range unsupported by cubiomes\n");
        return 2;
    }

    printf("{");
    print_meta("noise", "n/a", 0, 0, 0);
    printf(",\"lo\":\"%" PRIu64 "\",\"hi\":\"%" PRIu64 "\",\"first_octave\":%d,\"improved\":[", lo, hi, first_octave);

    PerlinNoise single;
    Xoroshiro xr = {lo, hi};
    xPerlinInit(&single, &xr);
    for (int p = 0; p < count; p++)
        printf("%s%.17g", p ? "," : "", samplePerlin(&single, points[3 * p], points[3 * p + 1], points[3 * p + 2], 0, 0));

    PerlinNoise octaves[64];
    DoublePerlinNoise dpn;
    Xoroshiro xr2 = {lo, hi};
    xDoublePerlinInit(&dpn, &xr2, octaves, amps, first_octave, amp_count, -1);
    printf("],\"octave\":[");
    for (int p = 0; p < count; p++)
        printf("%s%.17g", p ? "," : "", sampleOctave(&dpn.octA, points[3 * p], points[3 * p + 1], points[3 * p + 2]));
    printf("],\"normal\":[");
    for (int p = 0; p < count; p++)
        printf("%s%.17g", p ? "," : "", sampleDoublePerlin(&dpn, points[3 * p], points[3 * p + 1], points[3 * p + 2]));
    printf("]}\n");
    return 0;
}

int main(int argc, char **argv)
{
    if (argc < 2)
    {
        fprintf(stderr, "usage: cubiomes-dump biomes|points|climate|rng|noise [options]\n");
        return 2;
    }
    if (strcmp(argv[1], "biomes") == 0)
        return mode_biomes(argc, argv);
    if (strcmp(argv[1], "points") == 0)
        return mode_points(argc, argv);
    if (strcmp(argv[1], "climate") == 0)
        return mode_climate(argc, argv);
    if (strcmp(argv[1], "rng") == 0)
        return mode_rng(argc, argv);
    if (strcmp(argv[1], "noise") == 0)
        return mode_noise(argc, argv);
    fprintf(stderr, "unknown mode %s\n", argv[1]);
    return 2;
}
