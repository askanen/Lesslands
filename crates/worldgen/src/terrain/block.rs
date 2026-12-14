use std::fmt;

use lesslands_world::{BlockStates, PropertyValue, StateId};

macro_rules! blocks {
    ($($variant:ident => $java:literal, $bedrock:literal;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
        #[repr(u8)]
        pub enum Block {
            #[default]
            $($variant,)*
        }

        pub const BLOCKS: &[Block] = &[$(Block::$variant,)*];

        impl Block {
            pub fn java_name(self) -> &'static str {
                match self {
                    $(Self::$variant => $java,)*
                }
            }

            pub fn bedrock_name(self) -> &'static str {
                match self {
                    $(Self::$variant => $bedrock,)*
                }
            }
        }
    };
}

blocks! {
    Air => "minecraft:air", "minecraft:air";
    Stone => "minecraft:stone", "minecraft:stone";
    Water => "minecraft:water", "minecraft:water";
    Lava => "minecraft:lava", "minecraft:lava";
    Bedrock => "minecraft:bedrock", "minecraft:bedrock";
    Deepslate => "minecraft:deepslate", "minecraft:deepslate";
    Granite => "minecraft:granite", "minecraft:granite";
    Tuff => "minecraft:tuff", "minecraft:tuff";
    CopperOre => "minecraft:copper_ore", "minecraft:copper_ore";
    DeepslateIronOre => "minecraft:deepslate_iron_ore", "minecraft:deepslate_iron_ore";
    RawCopperBlock => "minecraft:raw_copper_block", "minecraft:raw_copper_block";
    RawIronBlock => "minecraft:raw_iron_block", "minecraft:raw_iron_block";
    GrassBlock => "minecraft:grass_block", "minecraft:grass_block";
    Dirt => "minecraft:dirt", "minecraft:dirt";
    CoarseDirt => "minecraft:coarse_dirt", "minecraft:coarse_dirt";
    Podzol => "minecraft:podzol", "minecraft:podzol";
    Mycelium => "minecraft:mycelium", "minecraft:mycelium";
    Mud => "minecraft:mud", "minecraft:mud";
    Sand => "minecraft:sand", "minecraft:sand";
    RedSand => "minecraft:red_sand", "minecraft:red_sand";
    Sandstone => "minecraft:sandstone", "minecraft:sandstone";
    RedSandstone => "minecraft:red_sandstone", "minecraft:red_sandstone";
    Gravel => "minecraft:gravel", "minecraft:gravel";
    SnowBlock => "minecraft:snow_block", "minecraft:snow";
    PowderSnow => "minecraft:powder_snow", "minecraft:powder_snow";
    Ice => "minecraft:ice", "minecraft:ice";
    PackedIce => "minecraft:packed_ice", "minecraft:packed_ice";
    Calcite => "minecraft:calcite", "minecraft:calcite";
    Terracotta => "minecraft:terracotta", "minecraft:hardened_clay";
    WhiteTerracotta => "minecraft:white_terracotta", "minecraft:white_terracotta";
    OrangeTerracotta => "minecraft:orange_terracotta", "minecraft:orange_terracotta";
    YellowTerracotta => "minecraft:yellow_terracotta", "minecraft:yellow_terracotta";
    BrownTerracotta => "minecraft:brown_terracotta", "minecraft:brown_terracotta";
    RedTerracotta => "minecraft:red_terracotta", "minecraft:red_terracotta";
    LightGrayTerracotta => "minecraft:light_gray_terracotta", "minecraft:light_gray_terracotta";
    Sulfur => "minecraft:sulfur", "minecraft:sulfur";
    Cinnabar => "minecraft:cinnabar", "minecraft:cinnabar";
}

impl Block {
    pub fn is_fluid(self) -> bool {
        matches!(self, Self::Water | Self::Lava)
    }

    pub fn is_air(self) -> bool {
        self == Self::Air
    }

    pub fn is_solid(self) -> bool {
        !self.is_air() && !self.is_fluid()
    }

    fn properties(self) -> Vec<(&'static str, PropertyValue)> {
        match self {
            Self::Water | Self::Lava => vec![("liquid_depth", PropertyValue::Int(0))],
            Self::Bedrock => vec![("infiniburn_bit", PropertyValue::Byte(0))],
            Self::Deepslate => vec![("pillar_axis", PropertyValue::String("y".into()))],
            _ => Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MissingBlock(pub &'static str);

impl fmt::Display for MissingBlock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "block data lacks {}", self.0)
    }
}

impl std::error::Error for MissingBlock {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Palette {
    states: Vec<StateId>,
    air: StateId,
}

impl Palette {
    pub fn resolve(states: &BlockStates) -> Result<Self, MissingBlock> {
        let mut out = Vec::with_capacity(BLOCKS.len());
        for block in BLOCKS {
            let name = block.bedrock_name();
            let id = if *block == Block::Air {
                states.air()
            } else {
                states
                    .find(name, &block.properties())
                    .ok_or(MissingBlock(name))?
            };
            out.push(id);
        }
        Ok(Self {
            states: out,
            air: states.air(),
        })
    }

    pub fn state(&self, block: Block) -> StateId {
        self.states.get(block as usize).copied().unwrap_or(self.air)
    }
}
