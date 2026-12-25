//! Reading glTF 2.0, as `.gltf` or `.glb`: the triangles of every mesh in the file's scene,
//! where its nodes and skeletons place them, as one mesh. Materials, animation and other
//! scenes are passed over.
//!
//! Only the part of the format that says where triangles are is described here, and every
//! index and size in it is checked, as the file may be broken.

use std::{cell::OnceCell, collections::HashMap, io};

use base64::{
    Engine, alphabet,
    engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig},
};
use glam::{Mat4, Quat, Vec3};
use percent_encoding::percent_decode_str;
use serde::{Deserialize, de::IgnoredAny};

use super::{ReadMeshError, TriangleMesh, joined};

/// The most triangles a scene may have. A small file can place one mesh many times over, and
/// each takes 36 bytes while it is read.
const MOST_TRIANGLES: usize = 50_000_000;
/// The most elements an accessor may have that are not in the file, but zero.
const MOST_ZEROS: usize = 1 << 24;

/// Reads base64 with or without the padding at its end, as some programs leave it off.
const BASE64: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

impl TriangleMesh {
    /// Reads the scene in a glTF file's `bytes` as one mesh, asking `read` for each other
    /// file it needs by its path from this one. Corners in exactly the same place become one
    /// vertex, as glTF repeats a vertex wherever its normal or texture changes.
    ///
    /// A mesh with a skeleton is posed as the file has it, before any animation.
    pub fn read_gltf(
        bytes: &[u8],
        read: impl Fn(&str) -> io::Result<Vec<u8>>,
    ) -> Result<Self, ReadMeshError> {
        let (json, binary) = if bytes.starts_with(b"glTF") {
            glb_chunks(bytes)?
        } else {
            (bytes, None)
        };
        let root: Root = serde_json::from_slice(json)
            .map_err(|error| ReadMeshError::Malformed(error.to_string()))?;
        if let Some(extension) = (root.extensions_required.iter()).find(|name| !can_ignore(name)) {
            return Err(ReadMeshError::Unsupported(format!(
                "the extension {extension}"
            )));
        }

        let buffers: Vec<OnceCell<Vec<u8>>> =
            root.buffers.iter().map(|_| OnceCell::new()).collect();
        if let (Some(first), Some(binary)) = (buffers.first(), binary)
            && root.buffers[0].uri.is_none()
        {
            _ = first.set(binary.to_vec());
        }
        let file = File {
            root,
            buffers,
            read,
        };
        let mesh = joined(&file.scene_corners()?);
        if mesh.is_empty() {
            return Err(ReadMeshError::NoTriangles);
        }
        Ok(mesh)
    }
}

/// Whether a file that needs the extension `name` has the same triangles read without it.
fn can_ignore(name: &str) -> bool {
    const IGNORED: [&str; 9] = [
        // Read as any other positions are, and read, so neither is missed.
        "KHR_mesh_quantization",
        "KHR_node_visibility",
        "KHR_animation_pointer",
        "KHR_interactivity",
        "KHR_lights_punctual",
        "KHR_node_hoverability",
        "KHR_node_selectability",
        "KHR_xmp_json_ld",
        "EXT_lights_image_based",
    ];
    IGNORED.contains(&name) || name.contains("_materials_") || name.contains("_texture_")
}

/// The JSON of a binary file, and the buffer after it, if there is one.
fn glb_chunks(bytes: &[u8]) -> Result<(&[u8], Option<&[u8]>), ReadMeshError> {
    const JSON: &[u8] = b"JSON";
    const BINARY: &[u8] = b"BIN\0";

    let number = |at: usize| {
        let bytes = bytes.get(at..)?.first_chunk()?;
        Some(u32::from_le_bytes(*bytes) as usize)
    };
    match number(4).ok_or(ReadMeshError::CutShort)? {
        2 => {}
        version => {
            return Err(ReadMeshError::Unsupported(format!(
                "glTF version {version}"
            )));
        }
    }
    // A chunk is its length, its kind, then what it holds.
    let chunk = |at: usize| {
        let kind = bytes.get(at + 4..at + 8)?;
        let held = bytes.get(at + 8..)?.get(..number(at)?)?;
        Some((kind, held))
    };
    let (kind, json) = chunk(12).ok_or(ReadMeshError::CutShort)?;
    if kind != JSON {
        return Err(ReadMeshError::Malformed(
            "it does not start with JSON".into(),
        ));
    }
    let after = 20 + json.len();
    if after >= bytes.len() {
        return Ok((json, None));
    }
    let (kind, binary) = chunk(after).ok_or(ReadMeshError::CutShort)?;
    Ok((json, (kind == BINARY).then_some(binary)))
}

/// A glTF file: its JSON, and its buffers as they are first needed.
struct File<R> {
    root: Root,
    buffers: Vec<OnceCell<Vec<u8>>>,
    read: R,
}

impl<R: Fn(&str) -> io::Result<Vec<u8>>> File<R> {
    /// The corners of every triangle in the file's scene.
    fn scene_corners(&self) -> Result<Vec<[Vec3; 3]>, ReadMeshError> {
        let placed = self.placed_nodes()?;
        let mut corners = Vec::new();
        for (node, transform) in self.root.nodes.iter().zip(&placed) {
            if let (
                Some(mesh),
                Some(Placed {
                    transform,
                    visible: true,
                }),
            ) = (node.mesh, transform)
            {
                if node.extensions.instancing.is_some() {
                    let instancing = "the extension EXT_mesh_gpu_instancing".into();
                    return Err(ReadMeshError::Unsupported(instancing));
                }
                let joints = (node.skin.map(|skin| self.joints(skin, &placed))).transpose()?;
                self.add_mesh(mesh, node, *transform, joints.as_deref(), &mut corners)?;
            }
        }
        Ok(corners)
    }

    /// Where each node is in the scene, or `None` for one that is not in it.
    fn placed_nodes(&self) -> Result<Vec<Option<Placed>>, ReadMeshError> {
        let nodes = &self.root.nodes;
        let mut placed = vec![None; nodes.len()];
        let scene = Placed {
            transform: Mat4::IDENTITY,
            visible: true,
        };
        let mut left: Vec<(usize, Placed)> = (self.top_nodes()?.into_iter())
            .map(|node| (node, scene))
            .collect();
        while let Some((index, parent)) = left.pop() {
            let node = nodes.get(index).ok_or(ReadMeshError::Missing("node"))?;
            let own = &node.extensions.visibility;
            let here = Placed {
                transform: parent.transform * node.transform(),
                visible: parent.visible && own.as_ref().is_none_or(|own| own.visible),
            };
            // Nodes are a tree. One met twice could go round for ever.
            if placed[index].replace(here).is_some() {
                return Err(ReadMeshError::Malformed(format!(
                    "node {index} is in more than one place"
                )));
            }
            left.extend(node.children.iter().map(|&child| (child, here)));
        }
        Ok(placed)
    }

    /// How each joint of the skin at `index` moves the vertices that follow it, with the
    /// nodes where they are `placed`.
    fn joints(&self, index: usize, placed: &[Option<Placed>]) -> Result<Vec<Mat4>, ReadMeshError> {
        const MISSING: ReadMeshError = ReadMeshError::Missing("joint");
        let skin = (self.root.skins.get(index)).ok_or(ReadMeshError::Missing("skin"))?;
        let mut joints = (skin.joints.iter())
            .map(|&joint| {
                let placed = placed.get(joint).copied().flatten().ok_or(MISSING)?;
                Ok(placed.transform)
            })
            .collect::<Result<Vec<Mat4>, _>>()?;
        if let Some(inverses) = skin.inverse_bind_matrices {
            // From the mesh's space to the joint's, as they were when the two were bound.
            let inverses = self.numbers::<16>(inverses, "MAT4")?;
            if inverses.len() < joints.len() {
                return Err(MISSING);
            }
            for (joint, inverse) in joints.iter_mut().zip(&inverses) {
                *joint *= Mat4::from_cols_array(inverse);
            }
        }
        Ok(joints)
    }

    /// How `joints` move each vertex of `primitive`: each by its share of the vertex's
    /// weights. `None` if its vertices follow no joints.
    fn poses(
        &self,
        primitive: &Primitive,
        joints: &[Mat4],
    ) -> Result<Option<Vec<Mat4>>, ReadMeshError> {
        // Each vertex's joints and their weights, four in each pair of attributes.
        let mut followed: Vec<Vec<(usize, f32)>> = Vec::new();
        for set in 0.. {
            let attribute = |name: &str| primitive.attributes.get(&format!("{name}_{set}"));
            let (Some(&joints), Some(&weights)) = (attribute("JOINTS"), attribute("WEIGHTS"))
            else {
                break;
            };
            let joints = self.numbers::<4>(joints, "VEC4")?;
            let weights = self.numbers::<4>(weights, "VEC4")?;
            followed.resize(followed.len().max(joints.len()), Vec::new());
            for ((followed, joints), weights) in followed.iter_mut().zip(joints).zip(weights) {
                followed.extend(joints.map(|joint| joint as usize).into_iter().zip(weights));
            }
        }
        if followed.is_empty() {
            return Ok(None);
        }
        let pose = |followed: &Vec<(usize, f32)>| {
            let mut pose = Mat4::ZERO;
            let mut total = 0.0;
            // A joint of no weight is often one the skin does not have.
            for &(joint, weight) in followed.iter().filter(|(_, weight)| *weight != 0.0) {
                pose += *joints.get(joint).ok_or(ReadMeshError::Missing("joint"))? * weight;
                total += weight;
            }
            // Weights rounded to be stored need not add up to one.
            Ok(if total > 0.0 {
                pose * total.recip()
            } else {
                // One that follows nothing goes with the skeleton all the same.
                *joints.first().ok_or(ReadMeshError::Missing("joint"))?
            })
        };
        followed
            .iter()
            .map(pose)
            .collect::<Result<_, _>>()
            .map(Some)
    }

    /// The nodes at the top of the scene the file opens on, or of its first. A file need not
    /// have scenes: then every node that is in no other.
    fn top_nodes(&self) -> Result<Vec<usize>, ReadMeshError> {
        let Root { scenes, nodes, .. } = &self.root;
        if scenes.is_empty() {
            let mut is_top = vec![true; nodes.len()];
            for &child in nodes.iter().flat_map(|node| &node.children) {
                *(is_top.get_mut(child)).ok_or(ReadMeshError::Missing("node"))? = false;
            }
            return Ok((0..nodes.len()).filter(|&node| is_top[node]).collect());
        }
        let scene = scenes.get(self.root.scene.unwrap_or(0));
        Ok(scene.ok_or(ReadMeshError::Missing("scene"))?.nodes.clone())
    }

    /// Adds the triangles of the mesh at `index` to `corners`, moved by its skin's `joints`, or
    /// by `transform` if it has none, and shaped as the `node` it is at has it.
    fn add_mesh(
        &self,
        index: usize,
        node: &Node,
        transform: Mat4,
        joints: Option<&[Mat4]>,
        corners: &mut Vec<[Vec3; 3]>,
    ) -> Result<(), ReadMeshError> {
        let mesh = (self.root.meshes.get(index)).ok_or(ReadMeshError::Missing("mesh"))?;
        for primitive in &mesh.primitives {
            let Some(&positions) = primitive.attributes.get("POSITION") else {
                continue;
            };
            // Points and lines have no surface.
            if !matches!(primitive.mode, TRIANGLES | TRIANGLE_STRIP | TRIANGLE_FAN) {
                continue;
            }
            let mut positions = self.numbers::<3>(positions, "VEC3")?;
            let weights = node.weights.as_ref().unwrap_or(&mesh.weights);
            for (target, &weight) in primitive.targets.iter().zip(weights) {
                let Some(&moves) = target.get("POSITION").filter(|_| weight != 0.0) else {
                    continue;
                };
                let moves = self.numbers::<3>(moves, "VEC3")?;
                for (position, by) in positions.iter_mut().zip(moves) {
                    *position = (Vec3::from(*position) + weight * Vec3::from(by)).into();
                }
            }
            let poses = match joints {
                Some(joints) => self.poses(primitive, joints)?,
                None => None,
            };
            let poses = poses.unwrap_or_else(|| vec![transform; positions.len()]);
            let positions: Vec<Vec3> = (positions.iter().zip(&poses))
                .map(|(&position, pose)| pose.transform_point3(position.into()))
                .collect();
            if !positions.iter().all(|position| position.is_finite()) {
                return Err(ReadMeshError::Malformed(
                    "a vertex is not three numbers".into(),
                ));
            }
            let vertices = match primitive.indices {
                Some(indices) => self.indices(indices)?,
                None => (0..positions.len()).collect(),
            };
            let corner = |at: usize| {
                let position = positions.get(vertices[at]).copied();
                position.ok_or(ReadMeshError::Missing("vertex"))
            };
            let count = match primitive.mode {
                TRIANGLES => vertices.len() / 3,
                _ => vertices.len().saturating_sub(2),
            };
            if corners.len() + count > MOST_TRIANGLES {
                let many = format!("more than {MOST_TRIANGLES} triangles");
                return Err(ReadMeshError::Unsupported(many));
            }
            for i in 0..count {
                let [a, b, c] = match primitive.mode {
                    TRIANGLES => [3 * i, 3 * i + 1, 3 * i + 2],
                    // Every other triangle of a strip is the other way round.
                    TRIANGLE_STRIP => [i, i + 1 + i % 2, i + 2 - i % 2],
                    _ => [0, i + 1, i + 2],
                };
                let [a_at, b_at, c_at] = [corner(a)?, corner(b)?, corner(c)?];
                // A mirrored mesh's triangles would face inwards.
                let mirrored = poses[vertices[a]].determinant() < 0.0;
                corners.push(if mirrored {
                    [a_at, c_at, b_at]
                } else {
                    [a_at, b_at, c_at]
                });
            }
        }
        Ok(())
    }

    /// The elements of the accessor at `index`, of `kind`: `N` numbers each.
    fn numbers<const N: usize>(
        &self,
        index: usize,
        kind: &str,
    ) -> Result<Vec<[f32; N]>, ReadMeshError> {
        let accessor = self.accessor(index, kind)?;
        let size = accessor.component_size()?;
        self.elements(accessor, N * size, |bytes| {
            std::array::from_fn(|i| accessor.number(&bytes[i * size..][..size]))
        })
    }

    fn indices(&self, index: usize) -> Result<Vec<usize>, ReadMeshError> {
        let accessor = self.accessor(index, "SCALAR")?;
        self.elements(accessor, accessor.component_size()?, whole_number)
    }

    /// The accessor at `index`, whose elements must be of `kind`.
    fn accessor(&self, index: usize, kind: &str) -> Result<&Accessor, ReadMeshError> {
        let accessor = self.root.accessors.get(index);
        let accessor = accessor.ok_or(ReadMeshError::Missing("accessor"))?;
        if accessor.kind != kind {
            let error = format!("accessor {index} is {}, not {kind}", accessor.kind);
            return Err(ReadMeshError::Malformed(error));
        }
        Ok(accessor)
    }

    /// Each of `accessor`'s elements, `size` bytes long, as `decode` reads it.
    fn elements<T>(
        &self,
        accessor: &Accessor,
        size: usize,
        decode: impl Fn(&[u8]) -> T,
    ) -> Result<Vec<T>, ReadMeshError> {
        let mut elements: Vec<T> = if let Some(view) = accessor.buffer_view {
            self.view_elements(view, accessor.byte_offset, accessor.count, size)?
                .map(&decode)
                .collect()
        } else if accessor.count <= MOST_ZEROS {
            let zero = vec![0; size];
            (0..accessor.count).map(|_| decode(&zero)).collect()
        } else {
            return Err(ReadMeshError::Missing("buffer view"));
        };
        if let Some(sparse) = &accessor.sparse {
            // Some elements are given again, apart, by their indices.
            let Sparse {
                count,
                indices,
                values,
            } = sparse;
            let index_size = component_size(indices.component_type)?;
            let indices =
                self.view_elements(indices.buffer_view, indices.byte_offset, *count, index_size)?;
            let values =
                self.view_elements(values.buffer_view, values.byte_offset, *count, size)?;
            for (index, value) in indices.zip(values) {
                let element = elements.get_mut(whole_number(index));
                *element.ok_or(ReadMeshError::Missing("vertex"))? = decode(value);
            }
        }
        Ok(elements)
    }

    /// `count` elements of `size` bytes in the buffer view `index`, from `offset` in it.
    fn view_elements(
        &self,
        index: usize,
        offset: usize,
        count: usize,
        size: usize,
    ) -> Result<impl Iterator<Item = &[u8]>, ReadMeshError> {
        let view = self.root.buffer_views.get(index);
        let view = view.ok_or(ReadMeshError::Missing("buffer view"))?;
        let stride = view.byte_stride.filter(|&stride| stride > 0);
        let stride = stride.unwrap_or(size);
        let held = (self.buffer(view.buffer)?.get(view.byte_offset..))
            .and_then(|bytes| bytes.get(..view.byte_length))
            .and_then(|bytes| bytes.get(offset..));
        let needed = match count {
            0 => Some(0),
            _ => (count - 1)
                .checked_mul(stride)
                .and_then(|bytes| bytes.checked_add(size)),
        };
        let bytes = held
            .zip(needed)
            .and_then(|(held, needed)| held.get(..needed));
        let bytes = bytes.ok_or(ReadMeshError::CutShort)?;
        Ok((0..count).map(move |i| &bytes[i * stride..][..size]))
    }

    fn buffer(&self, index: usize) -> Result<&[u8], ReadMeshError> {
        const MISSING: ReadMeshError = ReadMeshError::Missing("buffer");
        let (buffer, bytes) = (self.root.buffers.get(index))
            .zip(self.buffers.get(index))
            .ok_or(MISSING)?;
        if let Some(bytes) = bytes.get() {
            return Ok(bytes);
        }
        let uri = buffer.uri.as_deref().ok_or(MISSING)?;
        let read = if let Some(data) = uri.strip_prefix("data:") {
            let (_, data) = data.split_once(";base64,").ok_or(MISSING)?;
            BASE64
                .decode(data)
                .map_err(|error| ReadMeshError::Malformed(error.to_string()))?
        } else {
            let path = percent_decode_str(uri).decode_utf8_lossy();
            (self.read)(&path).map_err(|error| ReadMeshError::File {
                path: path.into_owned(),
                error: error.to_string(),
            })?
        };
        Ok(bytes.get_or_init(|| read))
    }
}

/// The whole number in 1, 2 or 4 little-endian `bytes`.
fn whole_number(bytes: &[u8]) -> usize {
    (bytes.iter().rev()).fold(0, |number, &byte| number << 8 | usize::from(byte))
}

const BYTE: u32 = 5120;
const UNSIGNED_BYTE: u32 = 5121;
const SHORT: u32 = 5122;
const UNSIGNED_SHORT: u32 = 5123;
const UNSIGNED_INT: u32 = 5125;
const FLOAT: u32 = 5126;

fn component_size(component_type: u32) -> Result<usize, ReadMeshError> {
    match component_type {
        BYTE | UNSIGNED_BYTE => Ok(1),
        SHORT | UNSIGNED_SHORT => Ok(2),
        UNSIGNED_INT | FLOAT => Ok(4),
        _ => Err(ReadMeshError::Malformed(format!(
            "{component_type} is no kind of number"
        ))),
    }
}

const TRIANGLES: u32 = 4;
const TRIANGLE_STRIP: u32 = 5;
const TRIANGLE_FAN: u32 = 6;

fn triangles() -> u32 {
    TRIANGLES
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Root {
    #[serde(default)]
    extensions_required: Vec<String>,
    scene: Option<usize>,
    #[serde(default)]
    scenes: Vec<Scene>,
    #[serde(default)]
    nodes: Vec<Node>,
    #[serde(default)]
    meshes: Vec<Mesh>,
    #[serde(default)]
    skins: Vec<Skin>,
    #[serde(default)]
    accessors: Vec<Accessor>,
    #[serde(default)]
    buffer_views: Vec<BufferView>,
    #[serde(default)]
    buffers: Vec<Buffer>,
}

#[derive(Deserialize)]
struct Scene {
    #[serde(default)]
    nodes: Vec<usize>,
}

/// Where a node is in the scene, and whether it and all it is in are shown.
#[derive(Clone, Copy)]
struct Placed {
    transform: Mat4,
    visible: bool,
}

/// A place in the scene, in its parent's: by `matrix`, or else by the other three.
#[derive(Deserialize)]
struct Node {
    #[serde(default)]
    children: Vec<usize>,
    mesh: Option<usize>,
    skin: Option<usize>,
    matrix: Option<[f32; 16]>,
    #[serde(default)]
    translation: [f32; 3],
    rotation: Option<[f32; 4]>,
    scale: Option<[f32; 3]>,
    /// How much of each of its mesh's targets to add, in place of the mesh's own weights.
    weights: Option<Vec<f32>>,
    #[serde(default)]
    extensions: NodeExtensions,
}

#[derive(Default, Deserialize)]
struct NodeExtensions {
    #[serde(rename = "KHR_node_visibility")]
    visibility: Option<Visibility>,
    /// Draws the node's mesh many times over.
    #[serde(rename = "EXT_mesh_gpu_instancing")]
    instancing: Option<IgnoredAny>,
}

#[derive(Deserialize)]
struct Visibility {
    #[serde(default = "shown")]
    visible: bool,
}

fn shown() -> bool {
    true
}

impl Node {
    fn transform(&self) -> Mat4 {
        if let Some(matrix) = &self.matrix {
            return Mat4::from_cols_array(matrix);
        }
        Mat4::from_scale_rotation_translation(
            self.scale.map_or(Vec3::ONE, Vec3::from),
            self.rotation.map_or(Quat::IDENTITY, Quat::from_array),
            self.translation.into(),
        )
    }
}

/// A skeleton for meshes to follow: the nodes that are its joints.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Skin {
    joints: Vec<usize>,
    inverse_bind_matrices: Option<usize>,
}

#[derive(Deserialize)]
struct Mesh {
    primitives: Vec<Primitive>,
    #[serde(default)]
    weights: Vec<f32>,
}

#[derive(Deserialize)]
struct Primitive {
    attributes: HashMap<String, usize>,
    indices: Option<usize>,
    #[serde(default = "triangles")]
    mode: u32,
    /// Other shapes, as what each adds to the attributes.
    #[serde(default)]
    targets: Vec<HashMap<String, usize>>,
}

/// Numbers in a buffer view: `count` elements of a `kind` such as `VEC3`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Accessor {
    buffer_view: Option<usize>,
    #[serde(default)]
    byte_offset: usize,
    component_type: u32,
    #[serde(default)]
    normalized: bool,
    count: usize,
    #[serde(rename = "type")]
    kind: String,
    sparse: Option<Sparse>,
}

impl Accessor {
    fn component_size(&self) -> Result<usize, ReadMeshError> {
        component_size(self.component_type)
    }

    /// The number in `bytes`, one component long. A normalized whole number is a fraction of
    /// the greatest it could be.
    fn number(&self, bytes: &[u8]) -> f32 {
        let whole = whole_number(bytes);
        let (number, greatest) = match self.component_type {
            FLOAT => return f32::from_bits(whole as u32),
            BYTE => (f32::from(whole as u8 as i8), f32::from(i8::MAX)),
            SHORT => (f32::from(whole as u16 as i16), f32::from(i16::MAX)),
            UNSIGNED_BYTE => (whole as f32, f32::from(u8::MAX)),
            UNSIGNED_SHORT => (whole as f32, f32::from(u16::MAX)),
            _ => (whole as f32, u32::MAX as f32),
        };
        if self.normalized {
            (number / greatest).max(-1.0)
        } else {
            number
        }
    }
}

#[derive(Deserialize)]
struct Sparse {
    count: usize,
    indices: SparseIndices,
    values: SparseValues,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SparseIndices {
    buffer_view: usize,
    #[serde(default)]
    byte_offset: usize,
    component_type: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SparseValues {
    buffer_view: usize,
    #[serde(default)]
    byte_offset: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BufferView {
    buffer: usize,
    #[serde(default)]
    byte_offset: usize,
    byte_length: usize,
    byte_stride: Option<usize>,
}

/// Bytes, in another file or in `uri` itself. Without one they are the binary file's own.
#[derive(Deserialize)]
struct Buffer {
    uri: Option<String>,
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    /// A file of one mesh: a unit square of two triangles in the xy plane, facing +z, in the
    /// buffer `square.bin`. `nodes` place it.
    fn square(nodes: Value) -> Value {
        json!({
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": nodes,
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "NORMAL": 9}, "indices": 1}]}],
            "accessors": [
                {"bufferView": 0, "componentType": FLOAT, "count": 4, "type": "VEC3"},
                {"bufferView": 1, "componentType": UNSIGNED_SHORT, "count": 6, "type": "SCALAR"},
            ],
            "bufferViews": [
                {"buffer": 0, "byteLength": 48},
                {"buffer": 0, "byteOffset": 48, "byteLength": 12},
            ],
            "buffers": [{"uri": "a%20square.bin", "byteLength": 60}],
        })
    }

    fn square_bytes() -> Vec<u8> {
        let positions = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0f32],
        ];
        let indices = [0, 1, 2, 0, 2, 3u16];
        let positions = positions.iter().flatten().flat_map(|x| x.to_le_bytes());
        positions
            .chain(indices.iter().flat_map(|i| i.to_le_bytes()))
            .collect()
    }

    fn read_with(json: &Value, bytes: Vec<u8>) -> Result<TriangleMesh, ReadMeshError> {
        TriangleMesh::read_gltf(json.to_string().as_bytes(), |path| {
            assert_eq!(path, "a square.bin");
            Ok(bytes.clone())
        })
    }

    fn read(json: &Value) -> Result<TriangleMesh, ReadMeshError> {
        read_with(json, square_bytes())
    }

    fn glb(json: &Value, binary: &[u8]) -> Vec<u8> {
        let mut json = json.to_string().into_bytes();
        json.resize(json.len().next_multiple_of(4), b' ');
        let mut bytes = b"glTF\x02\0\0\0".to_vec();
        let length = 12 + 8 + json.len() + 8 + binary.len();
        bytes.extend((length as u32).to_le_bytes());
        for (kind, held) in [(b"JSON", &json[..]), (b"BIN\0", binary)] {
            bytes.extend((held.len() as u32).to_le_bytes());
            bytes.extend(kind);
            bytes.extend(held);
        }
        bytes
    }

    fn unmoved() -> TriangleMesh {
        TriangleMesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::X + Vec3::Y, Vec3::Y],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        }
    }

    /// Twice the area of `mesh`'s triangles, along their normals.
    fn facing(mesh: &TriangleMesh) -> Vec3 {
        mesh.iter_triangles()
            .map(|t| (t.b - t.a).cross(t.c - t.a))
            .sum()
    }

    #[test]
    fn a_buffer_may_be_a_file_or_in_the_json_or_after_it() {
        let mut file = square(json!([{"mesh": 0}]));
        assert_eq!(read(&file), Ok(unmoved()));

        let data = BASE64.encode(square_bytes());
        file["buffers"][0]["uri"] = format!("data:application/octet-stream;base64,{data}").into();
        assert_eq!(read(&file), Ok(unmoved()));

        file["buffers"][0].as_object_mut().unwrap().remove("uri");
        let bytes = glb(&file, &square_bytes());
        let read = |bytes: &[u8]| TriangleMesh::read_gltf(bytes, |_| unreachable!());
        assert_eq!(read(&bytes), Ok(unmoved()));
        assert_eq!(
            read(&bytes[..bytes.len() - 1]),
            Err(ReadMeshError::CutShort)
        );
        assert_eq!(read(&bytes[..30]), Err(ReadMeshError::CutShort));
    }

    #[test]
    fn nodes_place_the_mesh_in_their_parents() {
        let mesh = read(&square(json!([
            {"children": [1, 2], "translation": [10, 0, 0]},
            {"mesh": 0, "scale": [2, 2, 2], "translation": [0, 5, 0]},
            {"mesh": 0, "matrix": [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 7, 1]},
            {"mesh": 0},
        ])))
        .unwrap();
        // The last node is in no scene.
        assert_eq!(mesh.triangles.len(), 4);
        for corner in [
            [10.0, 5.0, 0.0],
            [12.0, 7.0, 0.0],
            [10.0, 0.0, 7.0],
            [11.0, 1.0, 7.0],
        ] {
            assert!(mesh.positions.contains(&corner.into()), "{corner:?}");
        }
    }

    #[test]
    fn a_mirrored_mesh_still_faces_out() {
        let mesh = read(&square(json!([{"mesh": 0, "scale": [-1, 1, 1]}]))).unwrap();
        assert!(mesh.positions.contains(&Vec3::NEG_X));
        assert_eq!(facing(&mesh), 2.0 * Vec3::Z);
    }

    #[test]
    fn without_scenes_every_node_is_placed_once() {
        let mut file = square(json!([{"mesh": 0}, {"children": [0], "translation": [0, 0, 3]}]));
        file["scenes"] = json!([]);
        let mesh = read(&file).unwrap();
        assert_eq!(mesh.triangles.len(), 2);
        assert!(mesh.positions.iter().all(|position| position.z == 3.0));
    }

    /// The square bound to two joints: its left side to the first, its right to the second.
    /// The joints were both a unit up the z axis when bound; the second has moved since.
    fn skinned() -> (Value, Vec<u8>) {
        let mut file = square(json!([
            {"children": [1, 2, 3]},
            {"mesh": 0, "skin": 0, "translation": [50, 0, 0]},
            {"translation": [0, 0, 1]},
            {"translation": [3, 0, 1]},
        ]));
        file["skins"] = json!([{"joints": [2, 3], "inverseBindMatrices": 4}]);
        let attributes = &mut file["meshes"][0]["primitives"][0]["attributes"];
        attributes["JOINTS_0"] = 2.into();
        attributes["WEIGHTS_0"] = 3.into();
        file["accessors"].as_array_mut().unwrap().extend([
            json!({"bufferView": 2, "componentType": UNSIGNED_BYTE, "count": 4, "type": "VEC4"}),
            json!({"bufferView": 3, "componentType": UNSIGNED_BYTE, "normalized": true,
                "count": 4, "type": "VEC4"}),
            json!({"bufferView": 4, "componentType": FLOAT, "count": 2, "type": "MAT4"}),
        ]);
        file["bufferViews"].as_array_mut().unwrap().extend([
            json!({"buffer": 0, "byteOffset": 60, "byteLength": 16}),
            json!({"buffer": 0, "byteOffset": 76, "byteLength": 16}),
            json!({"buffer": 0, "byteOffset": 92, "byteLength": 128}),
        ]);
        let mut bytes = square_bytes();
        // Joint 9 is not there, and has no weight.
        bytes.extend([[0, 1, 9, 9]; 4].as_flattened());
        bytes.extend(
            [
                [255, 0, 0, 0],
                [0, 255, 0, 0],
                [0, 255, 0, 0],
                [255, 0, 0, 0],
            ]
            .as_flattened(),
        );
        let inverse = Mat4::from_translation(Vec3::NEG_Z).to_cols_array();
        bytes.extend(
            [inverse; 2]
                .as_flattened()
                .iter()
                .flat_map(|x| x.to_le_bytes()),
        );
        (file, bytes)
    }

    #[test]
    fn a_skinned_mesh_is_posed_by_its_joints_and_not_its_node() {
        let (file, mut bytes) = skinned();
        let right = |bytes: &[u8]| read_with(&file, bytes.to_vec()).unwrap().positions;
        let [zero, x, y] = [Vec3::ZERO, Vec3::X, Vec3::Y];
        assert_eq!(right(&bytes), [zero, 4.0 * x, 4.0 * x + y, y]);
        // The second vertex half by each joint, by weights that do not add up to one.
        bytes[80..84].copy_from_slice(&[100, 100, 0, 0]);
        let second = right(&bytes)[1];
        assert!(second.distance(2.5 * x) < 1e-6, "{second}");
        // One that follows nothing goes with the first joint.
        bytes[80..84].copy_from_slice(&[0; 4]);
        assert_eq!(right(&bytes)[1], x);
        let (mut file, _) = skinned();
        file["nodes"][0]["scale"] = json!([0.5, 0.5, 0.5]);
        assert_eq!(read_with(&file, bytes).unwrap().positions[1], 0.5 * x);
    }

    #[test]
    fn a_skeleton_that_mirrors_still_leaves_the_mesh_facing_out() {
        let (mut file, bytes) = skinned();
        file["nodes"][0]["scale"] = json!([-1, 1, 1]);
        let mesh = read_with(&file, bytes).unwrap();
        assert!(mesh.positions.contains(&(4.0 * Vec3::NEG_X)));
        assert_eq!(facing(&mesh), 8.0 * Vec3::Z);
    }

    #[test]
    fn a_broken_skin_is_refused() {
        for (at, to, missing) in [
            ("/nodes/1/skin", json!(1), "skin"),
            ("/skins/0/joints", json!([2, 9]), "joint"),
            // The second joint is not in the scene.
            ("/nodes/0/children", json!([1, 2]), "joint"),
            ("/skins/0/joints", json!([2]), "joint"),
            ("/accessors/4/count", json!(1), "joint"),
            ("/accessors/3/count", json!(5), ""),
        ] {
            let (mut file, bytes) = skinned();
            *file.pointer_mut(at).unwrap() = to;
            let expected = match missing {
                "" => ReadMeshError::CutShort,
                missing => ReadMeshError::Missing(missing),
            };
            assert_eq!(read_with(&file, bytes), Err(expected), "{at}");
        }
        // Joints for fewer vertices than there are.
        let (mut file, bytes) = skinned();
        file["accessors"][2]["count"] = 3.into();
        assert_eq!(
            read_with(&file, bytes),
            Err(ReadMeshError::Missing("vertex"))
        );
    }

    #[test]
    fn strips_and_fans_are_triangles_and_lines_are_nothing() {
        let mut file = square(json!([{"mesh": 0}]));
        let primitive = file["meshes"][0]["primitives"][0].as_object_mut().unwrap();
        // Its vertices in turn: a fan of them is the square.
        primitive.remove("indices");
        primitive.insert("mode".into(), TRIANGLE_FAN.into());
        assert_eq!(read(&file), Ok(unmoved()));

        let primitive = &mut file["meshes"][0]["primitives"][0];
        primitive["mode"] = TRIANGLE_STRIP.into();
        primitive["indices"] = 1.into();
        file["accessors"][1]["count"] = 4.into();
        let mut bytes = square_bytes();
        for (at, index) in [0u16, 1, 3, 2].iter().enumerate() {
            bytes[48 + 2 * at..][..2].copy_from_slice(&index.to_le_bytes());
        }
        let mesh = read_with(&file, bytes).unwrap();
        assert_eq!(mesh.triangles.len(), 2);
        assert_eq!(facing(&mesh), 2.0 * Vec3::Z);

        file["meshes"][0]["primitives"][0]["mode"] = 1.into();
        assert_eq!(read(&file), Err(ReadMeshError::NoTriangles));
    }

    #[test]
    fn positions_may_be_whole_numbers_set_apart() {
        let mut file = square(json!([{"mesh": 0}]));
        file["extensionsRequired"] = json!(["KHR_mesh_quantization", "KHR_materials_unlit"]);
        file["accessors"][0]["componentType"] = BYTE.into();
        file["accessors"][0]["normalized"] = true.into();
        file["bufferViews"][0]["byteStride"] = 4.into();
        let mut bytes = square_bytes();
        let corners = [[-127, 0, 0], [127, 0, 0], [127, 127, 0], [-128, 127, 0i8]];
        for (at, corner) in corners.iter().enumerate() {
            bytes[4 * at..][..3].copy_from_slice(&corner.map(|x| x as u8));
        }
        let mesh = read_with(&file, bytes).unwrap();
        let expected = [Vec3::NEG_X, Vec3::X, Vec3::X + Vec3::Y, Vec3::Y - Vec3::X];
        assert_eq!(mesh.positions, expected);
    }

    #[test]
    fn a_sparse_accessor_changes_some_elements() {
        let mut file = square(json!([{"mesh": 0}]));
        file["bufferViews"].as_array_mut().unwrap().extend([
            json!({"buffer": 0, "byteOffset": 60, "byteLength": 1}),
            json!({"buffer": 0, "byteOffset": 61, "byteLength": 12}),
        ]);
        file["accessors"][0]["sparse"] = json!({
            "count": 1,
            "indices": {"bufferView": 2, "componentType": UNSIGNED_BYTE},
            "values": {"bufferView": 3},
        });
        let mut bytes = square_bytes();
        bytes.push(2);
        bytes.extend([3.0, 4.0, 5.0f32].iter().flat_map(|x| x.to_le_bytes()));
        let mesh = read_with(&file, bytes.clone()).unwrap();
        assert_eq!(mesh.positions[2], Vec3::new(3.0, 4.0, 5.0));
        bytes[60] = 4;
        assert_eq!(
            read_with(&file, bytes),
            Err(ReadMeshError::Missing("vertex"))
        );
    }

    /// The square's third corner moves by a target whose accessor is only what is not zero.
    #[test]
    fn a_mesh_has_the_shape_its_weights_give_it() {
        let mut file = square(json!([{"mesh": 0}]));
        file["bufferViews"].as_array_mut().unwrap().extend([
            json!({"buffer": 0, "byteOffset": 60, "byteLength": 1}),
            json!({"buffer": 0, "byteOffset": 61, "byteLength": 12}),
        ]);
        file["accessors"].as_array_mut().unwrap().push(json!({
            "componentType": FLOAT, "count": 4, "type": "VEC3",
            "sparse": {
                "count": 1,
                "indices": {"bufferView": 2, "componentType": UNSIGNED_BYTE},
                "values": {"bufferView": 3},
            },
        }));
        file["meshes"][0]["primitives"][0]["targets"] = json!([{"POSITION": 2}]);
        let mut bytes = square_bytes();
        bytes.push(2);
        bytes.extend([4.0, 0.0, 0.0f32].iter().flat_map(|x| x.to_le_bytes()));
        let third = |file: &Value| read_with(file, bytes.clone()).unwrap().positions[2].x;
        assert_eq!(third(&file), 1.0);
        file["meshes"][0]["weights"] = json!([1]);
        assert_eq!(third(&file), 5.0);
        // The node's own weights come first.
        file["nodes"][0]["weights"] = json!([0.5]);
        assert_eq!(third(&file), 3.0);
    }

    #[test]
    fn hidden_nodes_and_all_in_them_are_left_out() {
        let hidden = |visible: bool| {
            let mut file = square(json!([
                {"children": [1, 2]},
                {"mesh": 0},
                {"children": [3], "extensions": {"KHR_node_visibility": {"visible": visible}}},
                {"mesh": 0, "translation": [0, 0, 1]},
            ]));
            file["extensionsRequired"] = json!(["KHR_node_visibility"]);
            read(&file).unwrap().triangles.len()
        };
        assert_eq!((hidden(true), hidden(false)), (4, 2));
    }

    #[test]
    fn what_would_come_in_wrong_or_never_end_is_refused() {
        let extension = json!({"EXT_mesh_gpu_instancing": {"attributes": {"TRANSLATION": 0}}});
        let file = square(json!([{"mesh": 0, "extensions": extension}]));
        assert!(matches!(read(&file), Err(ReadMeshError::Unsupported(_))));

        let mut file = square(json!([{"mesh": 0}]));
        file["accessors"][0] = json!({"componentType": FLOAT, "count": u32::MAX, "type": "VEC3"});
        assert_eq!(read(&file), Err(ReadMeshError::Missing("buffer view")));
    }

    #[test]
    fn base64_needs_no_padding() {
        let mut file = square(json!([{"mesh": 0}]));
        let mut bytes = square_bytes();
        bytes.push(0);
        let data = BASE64.encode(bytes);
        let bare = data.trim_end_matches('=');
        assert_ne!(bare, data);
        for data in [bare, &data] {
            file["buffers"][0]["uri"] = format!("data:;base64,{data}").into();
            assert_eq!(read(&file), Ok(unmoved()));
        }
    }

    /// Each change breaks the file somewhere it could be trusted by mistake.
    #[test]
    fn a_broken_file_is_refused() {
        use ReadMeshError::{CutShort, Malformed, Missing, Unsupported};

        let changed = |at: &str, to: Value| {
            let mut file = square(json!([{"mesh": 0}]));
            *file.pointer_mut(at).unwrap() = to;
            read(&file).unwrap_err()
        };
        for (at, to, error) in [
            ("/scene", json!(1), Missing("scene")),
            ("/scenes/0/nodes/0", json!(1), Missing("node")),
            ("/nodes/0/mesh", json!(1), Missing("mesh")),
            (
                "/meshes/0/primitives/0/indices",
                json!(2),
                Missing("accessor"),
            ),
            (
                "/meshes/0/primitives/0/attributes/POSITION",
                json!(2),
                Missing("accessor"),
            ),
            ("/accessors/0/bufferView", json!(2), Missing("buffer view")),
            (
                "/accessors/0/bufferView",
                json!(null),
                ReadMeshError::NoTriangles,
            ),
            ("/accessors/0/count", json!(3), Missing("vertex")),
            ("/accessors/0/count", json!(5), CutShort),
            ("/accessors/0/count", json!(usize::MAX), CutShort),
            ("/accessors/0/count", json!(0), Missing("vertex")),
            ("/bufferViews/1/byteOffset", json!(usize::MAX), CutShort),
            ("/bufferViews/1/buffer", json!(1), Missing("buffer")),
            ("/buffers/0/uri", json!(null), Missing("buffer")),
        ] {
            assert_eq!(changed(at, to.clone()), error, "{at} {to}");
        }
        for (at, to) in [
            ("/accessors/0/componentType", json!(1)),
            ("/accessors/0/type", json!("VEC2")),
            ("/buffers/0/uri", json!("data:;base64,?")),
            ("/nodes", json!([{"children": [0]}])),
            ("/nodes", json!([{"mesh": 0, "scale": [1e30, 1e300, 1]}])),
        ] {
            let error = changed(at, to.clone());
            assert!(matches!(error, Malformed(_)), "{at} {to}: {error}");
        }

        let mut file = square(json!([{"mesh": 0}]));
        file["extensionsRequired"] = json!(["KHR_draco_mesh_compression"]);
        let draco = "the extension KHR_draco_mesh_compression".to_string();
        assert_eq!(read(&file), Err(Unsupported(draco)));

        let file = square(json!([{"mesh": 0}])).to_string();
        let missing =
            TriangleMesh::read_gltf(file.as_bytes(), |_| Err(io::ErrorKind::NotFound.into()));
        assert!(matches!(missing, Err(ReadMeshError::File { path, .. }) if path == "a square.bin"));
        let read = |bytes: &[u8]| TriangleMesh::read_gltf(bytes, |_| unreachable!());
        assert!(matches!(read(b"solid"), Err(Malformed(_))));
        assert!(matches!(read(b"glTF\x01\0\0\0"), Err(Unsupported(_))));
    }
}
